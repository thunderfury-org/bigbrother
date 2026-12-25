use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use super::*;
use bigbrother_application::ports::{DownloadUrlRequest, DownloadUrlSource, LibraryGateway};
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path, query_param, query_param_is_missing},
};

fn dir_json(file_id: i64, name: &str, parent: i64) -> serde_json::Value {
    serde_json::json!({
        "fileId": file_id,
        "filename": name,
        "type": 1,
        "size": 0,
        "etag": format!("e{file_id}"),
        "parentFileId": parent,
        "trashed": 0
    })
}

fn list_template(last_file_id: i64, files: Vec<serde_json::Value>) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(serde_json::json!({
        "code": 0,
        "message": "ok",
        "data": {
            "lastFileId": last_file_id,
            "fileList": files
        }
    }))
}

async fn mock_list_page(
    server: &MockServer,
    parent: i64,
    request_last: i64,
    response_last: i64,
    files: Vec<serde_json::Value>,
    expected: u64,
) {
    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param("parentFileId", parent.to_string()))
        .and(query_param("lastFileId", request_last.to_string()))
        .and(query_param_is_missing("searchData"))
        .respond_with(list_template(response_last, files))
        .expect(expected)
        .mount(server)
        .await;
}

async fn mock_list_once(server: &MockServer, parent: i64, files: Vec<serde_json::Value>) {
    mock_list_page(server, parent, 0, -1, files, 1).await;
}

async fn mock_list_sequence(server: &MockServer, parent: i64, pages: Vec<Vec<serde_json::Value>>) {
    let templates = pages
        .into_iter()
        .map(|files| list_template(-1, files))
        .collect::<Vec<_>>();
    let expected = templates.len() as u64;
    let calls = AtomicUsize::new(0);
    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param("parentFileId", parent.to_string()))
        .and(query_param("lastFileId", "0"))
        .and(query_param_is_missing("searchData"))
        .respond_with(move |_: &wiremock::Request| {
            let index = calls.fetch_add(1, Ordering::SeqCst);
            templates
                .get(index)
                .cloned()
                .unwrap_or_else(|| ResponseTemplate::new(500))
        })
        .expect(expected)
        .mount(server)
        .await;
}

async fn mock_mkdir(server: &MockServer, dir_id: i64) {
    Mock::given(method("POST"))
        .and(path("/upload/v1/file/mkdir"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "dirID": dir_id }
        })))
        .expect(1)
        .mount(server)
        .await;
}

async fn mock_mkdir_already_exists(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/upload/v1/file/mkdir"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 1,
            "message": "exists"
        })))
        .expect(1)
        .mount(server)
        .await;
}

async fn mock_trash(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/api/v1/file/trash"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": {}
        })))
        .expect(1)
        .mount(server)
        .await;
}

fn unique_cache_dir() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir()
        .join(format!("bigbrother-library-gateway-{nanos}"))
        .display()
        .to_string()
}

async fn gateway(server: &MockServer) -> PanLibraryGateway {
    let client = pan123::Client::with_open_api_base(
        "test-user",
        "test-pass",
        &server.uri(),
        &unique_cache_dir(),
        server.uri().as_str(),
    );
    client
        .set_token_for_test(
            "test-token",
            time::OffsetDateTime::now_utc() + time::Duration::hours(1),
        )
        .await;
    PanLibraryGateway::new(client)
}

#[test]
fn map_download_url_error_preserves_expected_variants() {
    assert!(matches!(
        map_download_url_error(RequestError::Unauthorized),
        AppError::Unauthorized(_)
    ));
    assert!(matches!(
        map_download_url_error(RequestError::NotFound("missing".to_string())),
        AppError::NotFound(message) if message == "missing"
    ));
    assert!(matches!(
        map_download_url_error(RequestError::ShareCancelled("cancelled".to_string())),
        AppError::NotFound(message) if message == "cancelled"
    ));
    assert!(matches!(
        map_download_url_error(RequestError::TooManyRequests),
        AppError::ExternalService(message, false) if message.contains("too many requests")
    ));
    assert!(matches!(
        map_download_url_error(RequestError::BadRequest("bad".to_string())),
        AppError::ExternalService(message, false) if message.contains("bad")
    ));
    assert!(matches!(
        map_download_url_error(RequestError::ConnectError("conn".to_string())),
        AppError::ExternalService(message, false) if message.contains("conn")
    ));
    assert!(matches!(
        map_download_url_error(RequestError::Timeout("timeout".to_string())),
        AppError::ExternalService(message, false) if message.contains("timeout")
    ));
}

#[tokio::test]
async fn get_download_url_maps_empty_url_error() {
    let server = MockServer::start().await;
    let gateway = gateway(&server).await;

    Mock::given(method("GET"))
        .and(path("/api/v1/file/download_info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": {
                "downloadUrl": ""
            }
        })))
        .mount(&server)
        .await;

    let error = DownloadUrlSource::get_download_url(
        &gateway,
        &DownloadUrlRequest {
            drive_id: "pan123-main".to_owned(),
            remote_file_id: "99".to_owned(),
            provider_meta_json: None,
            user_agent: None,
        },
    )
    .await
    .unwrap_err();

    assert!(
        matches!(error, AppError::ExternalService(message, false) if message.contains("empty download url"))
    );
}

#[tokio::test]
async fn get_download_url_rejects_non_numeric_pan123_file_id() {
    let server = MockServer::start().await;
    let gateway = gateway(&server).await;

    let error = DownloadUrlSource::get_download_url(
        &gateway,
        &DownloadUrlRequest {
            drive_id: "pan123-main".to_owned(),
            remote_file_id: "not-a-number".to_owned(),
            provider_meta_json: None,
            user_agent: None,
        },
    )
    .await
    .unwrap_err();

    assert!(matches!(error, AppError::InvalidParameter(_)));
}

#[tokio::test]
async fn ensure_dir_walks_existing_path_without_search_and_caches_it() {
    let server = MockServer::start().await;
    let gateway = gateway(&server).await;
    mock_list_once(&server, 0, vec![dir_json(1, "remote", 0)]).await;
    mock_list_once(&server, 1, vec![dir_json(2, "电影", 1)]).await;
    mock_list_once(&server, 2, vec![dir_json(3, "华语", 2)]).await;
    mock_list_once(&server, 3, vec![dir_json(4, "A", 3)]).await;

    let first = gateway.ensure_dir("/remote/电影/华语/A").await.unwrap();
    let second = gateway.ensure_dir("/remote/电影/华语/A").await.unwrap();

    assert_eq!(first, "4");
    assert_eq!(second, "4");
}

#[tokio::test]
async fn ensure_dir_reuses_cached_prefix_for_a_new_leaf() {
    let server = MockServer::start().await;
    let gateway = gateway(&server).await;
    mock_list_once(&server, 0, vec![dir_json(1, "remote", 0)]).await;
    mock_list_once(&server, 1, vec![dir_json(2, "电影", 1)]).await;
    mock_list_once(&server, 2, vec![dir_json(3, "华语", 2)]).await;
    mock_list_sequence(
        &server,
        3,
        vec![vec![dir_json(4, "A", 3)], vec![dir_json(5, "B", 3)]],
    )
    .await;

    let first = gateway.ensure_dir("/remote/电影/华语/A").await.unwrap();
    let second = gateway.ensure_dir("/remote/电影/华语/B").await.unwrap();

    assert_eq!(first, "4");
    assert_eq!(second, "5");
}

#[tokio::test]
async fn ensure_dir_mkdirs_missing_leaf() {
    let server = MockServer::start().await;
    let gateway = gateway(&server).await;
    mock_list_once(&server, 0, vec![dir_json(1, "remote", 0)]).await;
    mock_list_once(&server, 1, vec![dir_json(2, "电影", 1)]).await;
    mock_list_once(&server, 2, vec![dir_json(3, "华语", 2)]).await;
    mock_list_once(&server, 3, vec![]).await;
    mock_mkdir(&server, 4).await;

    let id = gateway.ensure_dir("/remote/电影/华语/X").await.unwrap();

    assert_eq!(id, "4");
}

#[tokio::test]
async fn ensure_dir_lists_again_when_mkdir_already_exists() {
    let server = MockServer::start().await;
    let gateway = gateway(&server).await;
    mock_list_once(&server, 0, vec![dir_json(1, "remote", 0)]).await;
    mock_list_sequence(&server, 1, vec![vec![], vec![dir_json(2, "电影", 1)]]).await;
    mock_mkdir_already_exists(&server).await;

    let id = gateway.ensure_dir("/remote/电影").await.unwrap();

    assert_eq!(id, "2");
}

#[tokio::test]
async fn get_library_dir_id_by_path_uses_ensure_dir_cache() {
    let server = MockServer::start().await;
    let gateway = gateway(&server).await;
    let cloned = gateway.clone();
    mock_list_once(&server, 0, vec![dir_json(1, "remote", 0)]).await;
    mock_list_once(&server, 1, vec![dir_json(2, "电影", 1)]).await;

    let movie_id = gateway.ensure_dir("/remote/电影").await.unwrap();
    let remote_id = cloned.get_library_dir_id_by_path("/remote").await.unwrap();

    assert_eq!(movie_id, "2");
    assert_eq!(remote_id.as_deref(), Some("1"));
}

#[tokio::test]
async fn list_library_files_seeds_children_for_ensure_dir() {
    let server = MockServer::start().await;
    let gateway = gateway(&server).await;
    mock_list_once(&server, 0, vec![dir_json(1, "remote", 0)]).await;
    mock_list_once(&server, 1, vec![dir_json(2, "电影", 1)]).await;
    mock_list_once(&server, 2, vec![dir_json(3, "华语", 2)]).await;
    mock_list_once(&server, 3, vec![]).await;
    mock_mkdir(&server, 4).await;

    let root_id = gateway
        .get_library_dir_id_by_path("/remote")
        .await
        .unwrap()
        .unwrap();
    gateway.list_library_files(&root_id).await.unwrap();
    let id = gateway.ensure_dir("/remote/电影/华语/X").await.unwrap();

    assert_eq!(root_id, "1");
    assert_eq!(id, "4");
}

#[tokio::test]
async fn ensure_dir_finds_dir_from_second_list_page() {
    let server = MockServer::start().await;
    let gateway = gateway(&server).await;
    mock_list_page(&server, 0, 0, 50, vec![dir_json(1, "Movie1", 0)], 1).await;
    mock_list_page(&server, 0, 50, -1, vec![dir_json(101, "Movie101", 0)], 1).await;

    let id = gateway.ensure_dir("/Movie101").await.unwrap();

    assert_eq!(id, "101");
}

#[tokio::test]
async fn trash_invalidates_cached_dir_id() {
    let server = MockServer::start().await;
    let gateway = gateway(&server).await;
    mock_list_once(&server, 0, vec![dir_json(1, "remote", 0)]).await;
    mock_list_sequence(&server, 1, vec![vec![dir_json(2, "电影", 1)], vec![]]).await;
    mock_trash(&server).await;
    mock_mkdir(&server, 20).await;

    let first = gateway.ensure_dir("/remote/电影").await.unwrap();
    gateway
        .trash_library_files(&["2".to_owned()])
        .await
        .unwrap();
    let second = gateway.ensure_dir("/remote/电影").await.unwrap();

    assert_eq!(first, "2");
    assert_eq!(second, "20");
}

#[tokio::test]
async fn new_gateway_clears_dir_cache_while_clone_with_client_preserves_cache() {
    let server = MockServer::start().await;
    let gateway_v1 = gateway(&server).await;
    mock_list_sequence(
        &server,
        0,
        vec![
            vec![dir_json(100, "remote", 0)],
            vec![dir_json(200, "remote", 0)],
        ],
    )
    .await;

    // 1. Warm dir cache
    let first = gateway_v1.ensure_dir("/remote").await.unwrap();
    assert_eq!(first, "100");

    // 2. clone_with_client (e.g. password-only update) preserves cached root dir
    let pw_client = gateway_v1.pan123_client().clone_with_password("pw2");
    let gateway_pw = gateway_v1.clone_with_client(pw_client);
    let second = gateway_pw.ensure_dir("/remote").await.unwrap();
    assert_eq!(second, "100");

    // 3. PanLibraryGateway::new with fresh client clears dir cache and re-queries root
    let fresh_client =
        gateway_v1
            .pan123_client()
            .clone_fresh_with_credentials("bob", "pw", &server.uri());
    fresh_client
        .set_token_for_test(
            "test-token",
            time::OffsetDateTime::now_utc() + time::Duration::hours(1),
        )
        .await;
    let gateway_fresh = PanLibraryGateway::new(fresh_client);
    let third = gateway_fresh.ensure_dir("/remote").await.unwrap();
    assert_eq!(third, "200");

    server.verify().await;
}
