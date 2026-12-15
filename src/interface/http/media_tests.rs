use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::http::StatusCode as HttpStatusCode;

use super::*;
use crate::{
    application::ports::{
        CommitLibraryFileInput, DownloadUrlCache, DownloadUrlRequest, DownloadUrlSource,
        DriveFileUpsert, DriveRegistry, DriveRegistryHandle, LibraryFileMetadataInput,
        LibraryGateway, MediaDirectoryRecord, MediaItemUpsert, MediaLibraryRepo, RegisteredDrive,
    },
    domain::{
        drive::DriveProviderKind, import::LibraryFile, library::LibraryFileRole, media::MediaType,
        share::FileHash,
    },
    error::AppResult,
    infrastructure::{
        db::connect_in_memory_test_db, repo::media_library::SeaOrmMediaLibraryRepository,
    },
};

#[derive(Clone, Default)]
struct FakeCache {
    stored: Arc<Mutex<HashMap<String, String>>>,
}

#[async_trait::async_trait]
impl DownloadUrlCache for FakeCache {
    async fn get_download_url(&self, key: &str) -> AppResult<Option<String>> {
        Ok(self.stored.lock().unwrap().get(key).cloned())
    }

    async fn set_download_url(&self, key: &str, url: &str, _ttl: Duration) -> AppResult<()> {
        self.stored
            .lock()
            .unwrap()
            .insert(key.to_string(), url.to_string());
        Ok(())
    }
}

#[derive(Clone)]
enum FakeSourceResult {
    Url(String),
    NotFound,
    Error,
}

#[derive(Clone)]
struct FakeSource {
    result: FakeSourceResult,
}

#[async_trait::async_trait]
impl DownloadUrlSource for FakeSource {
    async fn get_download_url(&self, _request: &DownloadUrlRequest) -> AppResult<String> {
        match &self.result {
            FakeSourceResult::Url(url) => Ok(url.clone()),
            FakeSourceResult::NotFound => Err(AppError::NotFound("missing".to_string())),
            FakeSourceResult::Error => {
                Err(AppError::ExternalService("upstream failed".into(), false))
            }
        }
    }
}

#[derive(Clone)]
struct NoopGateway;

#[async_trait::async_trait]
impl LibraryGateway for NoopGateway {
    async fn list_library_files(&self, _dir_id: &str) -> AppResult<Vec<LibraryFile>> {
        Ok(Vec::new())
    }
    async fn get_library_dir_id_by_path(&self, _path: &str) -> AppResult<Option<String>> {
        Ok(None)
    }
    async fn ensure_dir(&self, _path: &str) -> AppResult<String> {
        Ok("0".to_owned())
    }
    async fn list_library_dir_ids(&self, _dir_id: &str) -> AppResult<HashMap<String, String>> {
        Ok(HashMap::new())
    }
    async fn mkdir_library_dir(
        &self,
        _parent_dir_id: &str,
        _folder_name: &str,
    ) -> AppResult<String> {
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
    async fn download_library_file(&self, _file_id: &str, _local_path: &str) -> AppResult<()> {
        Ok(())
    }
    async fn search_media_dirs(&self, _keyword: &str) -> AppResult<Vec<MediaDirectoryRecord>> {
        Ok(Vec::new())
    }
}

struct StaticDriveRegistry(Vec<RegisteredDrive>);

impl DriveRegistry for StaticDriveRegistry {
    fn list_enabled_drives(&self) -> Vec<RegisteredDrive> {
        self.0.clone()
    }
    fn get_drive(&self, drive_id: &str) -> Option<RegisteredDrive> {
        self.0.iter().find(|d| d.drive_id == drive_id).cloned()
    }
}

fn pan123_registry(drive_id: &str) -> DriveRegistryHandle {
    Arc::new(StaticDriveRegistry(vec![RegisteredDrive {
        drive_id: drive_id.to_owned(),
        name: "Pan123".to_owned(),
        provider: DriveProviderKind::Pan123,
        priority: 10,
        remote_path: "/lib".to_owned(),
        capabilities: DriveProviderKind::Pan123.capabilities(),
        gateway: Arc::new(NoopGateway),
    }]))
}

fn resolver(result: FakeSourceResult) -> ResolveDownloadUrlService {
    ResolveDownloadUrlService::new(FakeCache::default(), FakeSource { result })
}

#[tokio::test]
async fn test_redirect_missing_file_id() {
    let response = redirect_with_resolver(
        &resolver(FakeSourceResult::Url("https://example.com".into())),
        "test.mp4".to_string(),
        HashMap::new(),
        None,
    )
    .await;

    let (parts, _body) = response.into_parts();
    assert_eq!(parts.status, HttpStatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_redirect_empty_file_id() {
    let mut params = HashMap::new();
    params.insert("file_id".to_string(), "   ".to_string());

    let response = redirect_with_resolver(
        &resolver(FakeSourceResult::Url("https://example.com".into())),
        "test.mp4".to_string(),
        params,
        None,
    )
    .await;

    let (parts, body) = response.into_parts();
    assert_eq!(parts.status, HttpStatusCode::BAD_REQUEST);

    let body_bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    let body_str = String::from_utf8_lossy(&body_bytes);
    assert!(body_str.contains("file_id is required"));
}

#[tokio::test]
async fn test_redirect_invalid_media_file_id_returns_bad_request() {
    let mut params = HashMap::new();
    params.insert("media_file_id".to_string(), "not-int".to_string());

    let response = redirect_with_resolver(
        &resolver(FakeSourceResult::Url("https://example.com".into())),
        "test.mp4".to_string(),
        params,
        None,
    )
    .await;

    let (parts, _body) = response.into_parts();
    assert_eq!(parts.status, HttpStatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_redirect_from_cache() {
    let db = connect_in_memory_test_db().await;
    let repo: MediaLibraryRepo = Arc::new(SeaOrmMediaLibraryRepository::new(db));
    let committed = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: MediaItemUpsert {
                media_type: MediaType::Movie,
                tmdb_id: 27205,
                title: "Inception".to_owned(),
                original_title: None,
                year: Some("2010".to_owned()),
                category: Some("电影".to_owned()),
                subcategory: Some("欧美".to_owned()),
                library_dir_rel_path: "电影/欧美/Inception (2010) {tmdb-27205}".to_owned(),
            },
            episode: None,
            drive_file: DriveFileUpsert {
                drive_id: "pan123-main".to_owned(),
                remote_file_id: "12345".to_owned(),
                parent_remote_file_id: Some("1".to_owned()),
                file_name: "test.mp4".to_owned(),
                remote_path: "/lib/test.mp4".to_owned(),
                is_dir: false,
                size: 1000,
                hash: None,
                provider_meta_json: None,
            },
            library_file: LibraryFileMetadataInput {
                file_role: LibraryFileRole::Video,
                subtitle_lang: None,
                logical_rel_path: "电影/欧美/Inception (2010) {tmdb-27205}/test.mp4".to_owned(),
                file_name: "test.mp4".to_owned(),
                extension: ".mp4".to_owned(),
                resolution: None,
                quality: None,
                video_codec: None,
                audio_codec: None,
                hdr: None,
                release_group: None,
            },
        })
        .await
        .unwrap();
    let registry = pan123_registry("pan123-main");
    let cache = FakeCache::default();
    let test_url = "https://example.com/download/test.mp4";

    let resolver = ResolveDownloadUrlService::new_with_library(
        cache.clone(),
        FakeSource {
            result: FakeSourceResult::Url(test_url.to_string()),
        },
        repo.clone(),
        registry.clone(),
    );
    resolver
        .resolve("pan123-main", "12345", None)
        .await
        .unwrap();

    let resolver = ResolveDownloadUrlService::new_with_library(
        cache,
        FakeSource {
            result: FakeSourceResult::NotFound,
        },
        repo,
        registry,
    );

    let mut params = HashMap::new();
    params.insert(
        "media_file_id".to_string(),
        committed.record.library_file.id.to_string(),
    );

    let response = redirect_with_resolver(&resolver, "test.mp4".to_string(), params, None).await;

    let (parts, _body) = response.into_parts();
    assert_eq!(parts.status, HttpStatusCode::FOUND);
    assert_eq!(parts.headers.get("location").unwrap(), test_url);
}

#[tokio::test]
async fn test_redirect_not_found() {
    let db = connect_in_memory_test_db().await;
    let repo: MediaLibraryRepo = Arc::new(SeaOrmMediaLibraryRepository::new(db));
    let resolver = ResolveDownloadUrlService::new_with_library(
        FakeCache::default(),
        FakeSource {
            result: FakeSourceResult::NotFound,
        },
        repo,
        pan123_registry("pan123-main"),
    );

    let response = redirect_with_resolver(
        &resolver,
        "test.mp4".to_string(),
        HashMap::from([("media_file_id".to_string(), "12345".to_string())]),
        None,
    )
    .await;

    let (parts, _body) = response.into_parts();
    assert_eq!(parts.status, HttpStatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_redirect_dependency_error_maps_to_bad_gateway() {
    let db = connect_in_memory_test_db().await;
    let repo: MediaLibraryRepo = Arc::new(SeaOrmMediaLibraryRepository::new(db));
    let resolver = ResolveDownloadUrlService::new_with_library(
        FakeCache::default(),
        FakeSource {
            result: FakeSourceResult::Error,
        },
        repo,
        pan123_registry("pan123-main"),
    );

    // Pre-sync legacy fallback calls the source and maps ExternalService -> 502 Bad Gateway.
    let response = redirect_with_resolver(
        &resolver,
        "test.mp4".to_string(),
        HashMap::from([("file_id".to_string(), "12345".to_string())]),
        None,
    )
    .await;

    let (parts, _body) = response.into_parts();
    assert_eq!(parts.status, HttpStatusCode::BAD_GATEWAY);
}
