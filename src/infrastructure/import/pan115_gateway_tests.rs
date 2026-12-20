use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use serde_json::json;
use time::Duration;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_string_contains, header, method, path, query_param},
};

use super::*;
use crate::infrastructure::client::pan115_drive::Pan115BaseUrls;

static GATEWAY_TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempGatewayDir {
    path: PathBuf,
}

impl TempGatewayDir {
    fn new() -> Self {
        let n = GATEWAY_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("bb-pan115-gw-test-{}-{n}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn as_str(&self) -> &str {
        self.path.to_str().unwrap()
    }
}

impl Drop for TempGatewayDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

async fn test_gateway(server: &MockServer, cookie: &str) -> Pan115LibraryGateway {
    let dir = Box::leak(Box::new(TempGatewayDir::new()));
    let uri = server.uri();
    let bases = Pan115BaseUrls {
        passport_base: uri.clone(),
        qrcode_base: uri.clone(),
        pro_api_base: uri.clone(),
        web_api_base: uri,
    };
    let client = Pan115DriveClient::with_bases("", "", cookie, dir.as_str(), bases);
    client
        .set_open_api_token_for_test(
            "at_gw",
            "rt_gw",
            time::OffsetDateTime::now_utc() + Duration::hours(2),
        )
        .await;
    Pan115LibraryGateway::new(client)
}

#[tokio::test]
async fn list_library_files_populates_pickcode_meta_json() {
    let server = MockServer::start().await;
    let gw = test_gateway(&server, "").await;

    Mock::given(method("GET"))
        .and(path("/open/ufile/files"))
        .and(query_param("cid", "200"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "count": 2,
            "data": [
                { "fid": "201", "pid": "200", "fc": "0", "fn": "SubDir", "fs": 0, "sha1": "", "pc": "pc_dir", "aid": "1" },
                { "fid": "202", "pid": "200", "fc": "1", "fn": "Movie.mkv", "fs": 4096, "sha1": "SHA1HEX", "pc": "pc_movie_1", "aid": "1" }
            ]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let entries = gw.list_library_files("200").await.unwrap();
    assert_eq!(entries.len(), 2);
    assert!(entries[0].is_dir);
    assert!(entries[0].provider_meta_json.is_none());
    assert!(!entries[1].is_dir);
    assert_eq!(entries[1].hash, "SHA1HEX");
    assert_eq!(
        entries[1].provider_meta_json.as_deref(),
        Some(r#"{"pickcode":"pc_movie_1"}"#)
    );
}

#[tokio::test]
async fn ensure_dir_walks_and_creates_missing_folders_and_caches() {
    let server = MockServer::start().await;
    let gw = test_gateway(&server, "").await;

    Mock::given(method("POST"))
        .and(path("/open/folder/get_info"))
        .and(body_string_contains("path=%2FMedia%2FMovies"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "data": []
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/open/ufile/files"))
        .and(query_param("cid", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "count": 1,
            "data": [
                { "fid": "10", "pid": "0", "fc": "0", "fn": "Media", "fs": 0, "aid": "1" }
            ]
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/open/ufile/files"))
        .and(query_param("cid", "10"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "count": 0,
            "data": []
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/open/folder/add"))
        .and(body_string_contains("pid=10"))
        .and(body_string_contains("file_name=Movies"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "data": { "file_id": "20", "file_name": "Movies" }
        })))
        .expect(1)
        .mount(&server)
        .await;

    assert_eq!(gw.ensure_dir("/Media/Movies").await.unwrap(), "20");
    // Second call uses dir_cache without network calls
    assert_eq!(gw.ensure_dir("/Media/Movies").await.unwrap(), "20");
    assert_eq!(
        gw.get_library_dir_id_by_path("/Media/Movies")
            .await
            .unwrap(),
        Some("20".to_owned())
    );
    server.verify().await;
}

#[tokio::test]
async fn save_from_share_with_meta_snapshots_saves_renames_and_returns_pickcode() {
    let server = MockServer::start().await;
    let gw = test_gateway(&server, "UID=u; CID=c; SEID=s").await;
    assert!(gw.is_share_save_ready());

    // Before snapshot
    Mock::given(method("GET"))
        .and(path("/open/ufile/files"))
        .and(query_param("cid", "300"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "count": 1,
            "data": [
                { "fid": "301", "pid": "300", "fc": "1", "fn": "Existing.mkv", "fs": 100, "sha1": "OLD", "pc": "pc_old", "aid": "1" }
            ]
        })))
        .up_to_n_times(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/webapi/share/receive"))
        .and(header("cookie", "UID=u; CID=c; SEID=s"))
        .and(body_string_contains("share_code=sc115"))
        .and(body_string_contains("receive_code=pass"))
        .and(body_string_contains("file_id=src_99"))
        .and(body_string_contains("cid=300"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "errno": 0,
            "error": ""
        })))
        .expect(1)
        .mount(&server)
        .await;

    // After snapshot
    Mock::given(method("GET"))
        .and(path("/open/ufile/files"))
        .and(query_param("cid", "300"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "count": 2,
            "data": [
                { "fid": "301", "pid": "300", "fc": "1", "fn": "Existing.mkv", "fs": 100, "sha1": "OLD", "pc": "pc_old", "aid": "1" },
                { "fid": "302", "pid": "300", "fc": "1", "fn": "Raw.Share.Name.mkv", "fs": 5000, "sha1": "NEWSHA1", "pc": "pc_saved_302", "aid": "1" }
            ]
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/open/ufile/update"))
        .and(body_string_contains("file_id=302"))
        .and(body_string_contains("file_name=Inception+%282010%29.mkv"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "state": true, "code": 0 })))
        .expect(1)
        .mount(&server)
        .await;

    let saved = gw
        .save_from_share_with_meta(&ShareSaveFileRequest {
            share_url: "https://115cdn.com/s/sc115?password=pass".to_owned(),
            target_parent_dir_id: "300".to_owned(),
            target_file_name: "Inception (2010).mkv".to_owned(),
            source_file_id: Some("src_99".to_owned()),
            source_file_token: None,
            source_file_name: None,
            hash: FileHash::Sha1("NEWSHA1".to_owned()),
            size: 5000,
        })
        .await
        .unwrap()
        .expect("saved file expected");

    assert_eq!(saved.remote_file_id, "302");
    assert_eq!(
        saved.provider_meta_json.as_deref(),
        Some(r#"{"pickcode":"pc_saved_302"}"#)
    );
    server.verify().await;
}

#[tokio::test]
async fn download_url_uses_pickcode_meta_or_falls_back_to_get_info_once_and_forwards_ua() {
    let server = MockServer::start().await;
    let gw = test_gateway(&server, "").await;
    assert!(gw.scopes_download_url_by_user_agent("pan115-main"));

    // 1. Uses provider_meta_json pickcode (also accepts legacy pick_code alias) directly
    Mock::given(method("POST"))
        .and(path("/open/ufile/downurl"))
        .and(header("user-agent", "VLC/3.0"))
        .and(body_string_contains("pick_code=pc_from_meta"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "data": {
                "501": {
                    "pick_code": "pc_from_meta",
                    "url": { "url": "https://cdn.115.example/v1?t=1900000000" }
                }
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let url1 = DownloadUrlSource::get_download_url(
        &gw,
        &DownloadUrlRequest {
            drive_id: "pan115-main".to_owned(),
            remote_file_id: "501".to_owned(),
            provider_meta_json: Some(r#"{"pick_code":"pc_from_meta"}"#.to_owned()),
            user_agent: Some("VLC/3.0".to_owned()),
        },
    )
    .await
    .unwrap();
    assert_eq!(url1, "https://cdn.115.example/v1?t=1900000000");

    // 2. Falls back once to get_info when provider_meta_json is None, omitting empty UA header
    Mock::given(method("GET"))
        .and(path("/open/folder/get_info"))
        .and(query_param("file_id", "502"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "data": {
                "file_id": "502",
                "file_name": "Ep2.mkv",
                "pick_code": "pc_from_info",
                "file_category": "1",
                "size_byte": 2000
            }
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/open/ufile/downurl"))
        .and(|req: &wiremock::Request| !req.headers.contains_key("user-agent"))
        .and(body_string_contains("pick_code=pc_from_info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "data": {
                "502": {
                    "pick_code": "pc_from_info",
                    "url": { "url": "https://cdn.115.example/v2" }
                }
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let url2 = DownloadUrlSource::get_download_url(
        &gw,
        &DownloadUrlRequest {
            drive_id: "pan115-main".to_owned(),
            remote_file_id: "502".to_owned(),
            provider_meta_json: None,
            user_agent: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(url2, "https://cdn.115.example/v2");
    server.verify().await;
}

#[tokio::test]
async fn upload_is_explicitly_rejected_for_pan115() {
    let server = MockServer::start().await;
    let gw = test_gateway(&server, "").await;
    let err = gw
        .upload(
            "0",
            "test.mkv",
            &FileHash::Sha1("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned()),
            100,
        )
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::InvalidParameter(_)));
}

#[tokio::test]
async fn download_library_file_maps_errors_through_map_client_error_as_retryable() {
    let server = MockServer::start().await;
    let gw = test_gateway(&server, "").await;
    let temp = TempGatewayDir::new();
    let local_path = temp.path.join("sub.srt");

    Mock::given(method("GET"))
        .and(path("/open/folder/get_info"))
        .and(query_param("file_id", "601"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "data": {
                "file_id": "601",
                "file_name": "sub.srt",
                "pick_code": "pc_601",
                "file_category": "1",
                "size_byte": 12
            }
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/open/ufile/downurl"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": true,
            "code": 0,
            "data": {
                "601": {
                    "pick_code": "pc_601",
                    "url": { "url": format!("{}/cdn/sub_fail", server.uri()) }
                }
            }
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/cdn/sub_fail"))
        .respond_with(ResponseTemplate::new(503).set_body_string("service unavailable"))
        .mount(&server)
        .await;

    let err = gw
        .download_library_file("601", local_path.to_str().unwrap())
        .await
        .unwrap_err();
    assert!(
        matches!(err, AppError::ExternalService(_, true)),
        "expected retryable ExternalService error, got {err:?}"
    );
}
