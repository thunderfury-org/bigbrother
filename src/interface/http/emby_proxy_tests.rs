use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::http::StatusCode;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path, query_param},
};

use super::*;
use crate::{
    application::{
        ports::{
            CommitLibraryFileInput, DownloadUrlRequest, DownloadUrlSource, DriveFileUpsert,
            DriveRegistry, DriveRegistryHandle, LibraryFileMetadataInput, LibraryGateway,
            MediaDirectoryRecord, MediaItemUpsert, MediaLibraryRepo, RegisteredDrive,
        },
        resolve_download_url::ResolveDownloadUrlService,
    },
    domain::{
        drive::DriveProviderKind, import::LibraryFile, library::LibraryFileRole, media::MediaType,
        share::FileHash,
    },
    infrastructure::{
        cache::Cache, db::connect_in_memory_test_db,
        repo::media_library::SeaOrmMediaLibraryRepository,
    },
};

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

#[derive(Clone, Default)]
struct RecordingSource {
    calls: Arc<AtomicUsize>,
    requests: Arc<Mutex<Vec<DownloadUrlRequest>>>,
}

#[async_trait::async_trait]
impl DownloadUrlSource for RecordingSource {
    fn scopes_download_url_by_user_agent(&self, drive_id: &str) -> bool {
        drive_id.starts_with("pan115")
    }

    async fn get_download_url(&self, request: &DownloadUrlRequest) -> AppResult<String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.requests.lock().unwrap().push(request.clone());
        Ok(format!(
            "https://cdn.example/{}/{}",
            request.drive_id, request.remote_file_id
        ))
    }
}

#[tokio::test]
async fn emby_proxy_rewrites_and_resolves_local_media_file_id_with_user_agent() {
    let db = connect_in_memory_test_db().await;
    let repo: MediaLibraryRepo = Arc::new(SeaOrmMediaLibraryRepository::new(db.clone()));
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
                drive_id: "pan115-main".to_owned(),
                remote_file_id: "pc_777".to_owned(),
                parent_remote_file_id: Some("1".to_owned()),
                file_name: "Inception.mkv".to_owned(),
                remote_path: "/lib/Inception.mkv".to_owned(),
                is_dir: false,
                size: 1000,
                hash: None,
                provider_meta_json: Some(r#"{"pickcode":"pc_777"}"#.to_owned()),
            },
            library_file: LibraryFileMetadataInput {
                file_role: LibraryFileRole::Video,
                subtitle_lang: None,
                logical_rel_path: "电影/欧美/Inception (2010) {tmdb-27205}/Inception.mkv"
                    .to_owned(),
                file_name: "Inception.mkv".to_owned(),
                extension: ".mkv".to_owned(),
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
    let media_file_id = committed.record.library_file.id;

    let upstream = MockServer::start().await;
    let strm_url = format!(
        "http://bb.example:3100/d/电影/欧美/Inception (2010) {{tmdb-27205}}/Inception.mkv?media_file_id={media_file_id}"
    );
    Mock::given(method("POST"))
        .and(path("/emby/Items/7/PlaybackInfo"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "MediaSources": [{
                "Id": "mediasource_7",
                "ItemId": "7",
                "Path": strm_url,
                "DirectStreamUrl": "/Videos/7/stream?MediaSourceId=mediasource_7&api_key=emby-key",
                "SupportsDirectPlay": false,
                "SupportsTranscoding": true,
                "TranscodingUrl": "/Videos/7/master.m3u8"
            }]
        })))
        .mount(&upstream)
        .await;
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("Ids", "7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "Items": [{
                "MediaSources": [{
                    "Id": "mediasource_7",
                    "Path": strm_url
                }]
            }]
        })))
        .mount(&upstream)
        .await;

    let registry: DriveRegistryHandle = Arc::new(StaticDriveRegistry(vec![RegisteredDrive {
        drive_id: "pan115-main".to_owned(),
        name: "115".to_owned(),
        provider: DriveProviderKind::Pan115,
        priority: 10,
        remote_path: "/lib".to_owned(),
        capabilities: DriveProviderKind::Pan115.capabilities(),
        gateway: Arc::new(NoopGateway),
    }]));
    let source = RecordingSource::default();
    let service =
        ResolveDownloadUrlService::new_with_library(Cache::new(db), source.clone(), repo, registry);

    let ctx = EmbyProxyContext::new(
        upstream.uri(),
        Some("emby-key".to_owned()),
        "http://bb.example:3100".to_owned(),
        "/d".to_owned(),
        DbFirstDownloadUrlResolver { resolver: service },
    )
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, new_router(ctx)).await.unwrap();
    });

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();

    // 1. PlaybackInfo is rewritten for ?media_file_id=
    let info: serde_json::Value = client
        .post(format!("http://{addr}/emby/Items/7/PlaybackInfo"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(info["MediaSources"][0]["SupportsDirectPlay"], true);
    assert_eq!(info["MediaSources"][0]["SupportsTranscoding"], false);
    assert_eq!(
        info["MediaSources"][0]["DirectStreamUrl"],
        "/Videos/7/stream?MediaSourceId=mediasource_7&Static=true&api_key=emby-key"
    );

    // 2. /emby/Videos/7/stream resolves DB-first, forwards UA, and returns 302 Found
    let stream_resp = client
        .get(format!(
            "http://{addr}/emby/Videos/7/stream?MediaSourceId=mediasource_7&Static=true"
        ))
        .header("User-Agent", "Infuse/8.1")
        .send()
        .await
        .unwrap();
    assert_eq!(stream_resp.status(), StatusCode::FOUND);
    assert_eq!(
        stream_resp.headers().get("location").unwrap(),
        "https://cdn.example/pan115-main/pc_777"
    );
    let reqs = source.requests.lock().unwrap().clone();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].user_agent.as_deref(), Some("Infuse/8.1"));
    assert_eq!(
        reqs[0].provider_meta_json.as_deref(),
        Some(r#"{"pickcode":"pc_777"}"#)
    );

    server.abort();
}
