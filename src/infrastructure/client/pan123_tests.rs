use std::time::{SystemTime, UNIX_EPOCH};

use super::*;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{header, method, path, query_param},
};

fn unique_cache_dir() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir()
        .join(format!("bigbrother-pan123-{nanos}"))
        .display()
        .to_string()
}

async fn client(server: &MockServer) -> Client {
    let client = Client::with_open_api_base(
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
    client
}

fn file_json(
    file_id: i64,
    file_name: &str,
    file_type: i32,
    parent_file_id: i64,
) -> serde_json::Value {
    serde_json::json!({
        "fileId": file_id,
        "filename": file_name,
        "type": file_type,
        "size": 1234,
        "etag": format!("etag-{file_id}"),
        "parentFileId": parent_file_id,
    })
}

#[test]
fn process_response_maps_common_error_codes() {
    let client = Client::new(
        "test-user",
        "test-pass",
        "http://api.test",
        "/tmp/pan123-tests",
    );

    assert!(matches!(
        client.process_response::<serde_json::Value>(CommonResponse {
            code: 1,
            message: "exists".to_string(),
            data: None,
        }),
        Err(RequestError::AlreadyExists)
    ));
    assert!(matches!(
        client.process_response::<serde_json::Value>(CommonResponse {
            code: 401,
            message: "unauthorized".to_string(),
            data: None,
        }),
        Err(RequestError::Unauthorized)
    ));
    assert!(matches!(
        client.process_response::<serde_json::Value>(CommonResponse {
            code: 429,
            message: "busy".to_string(),
            data: None,
        }),
        Err(RequestError::TooManyRequests)
    ));
    assert!(matches!(
        client.process_response::<serde_json::Value>(CommonResponse {
            code: 5066,
            message: "missing".to_string(),
            data: None,
        }),
        Err(RequestError::NotFound(message)) if message == "missing"
    ));
    assert!(matches!(
        client.process_response::<serde_json::Value>(CommonResponse {
            code: 5103,
            message: "此分享不存在".to_string(),
            data: None,
        }),
        Err(RequestError::ShareCancelled(message)) if message == "此分享不存在"
    ));
    assert!(matches!(
        client.process_response::<serde_json::Value>(CommonResponse {
            code: 5104,
            message: "分享已过期".to_string(),
            data: None,
        }),
        Err(RequestError::ShareCancelled(message)) if message == "分享已过期"
    ));
}

#[test]
fn write_then_read_token_cache_file_round_trips() {
    let cache_dir = unique_cache_dir();
    let client = Client::new("test-user", "test-pass", "http://api.test", &cache_dir);
    let token = CachedToken {
        access_token: "cached-token".to_string(),
        refresh_token: "cached-refresh".to_string(),
        expired_at: time::OffsetDateTime::now_utc() + time::Duration::hours(1),
    };

    client
        .write_token_to_cache_file(TOKEN_CACHE_FILE, &token)
        .unwrap();
    let loaded = client
        .read_token_from_cache_file(TOKEN_CACHE_FILE)
        .unwrap()
        .unwrap();

    assert_eq!(loaded.access_token, "cached-token");
    assert_eq!(loaded.refresh_token, "cached-refresh");

    let _ = fs::remove_dir_all(cache_dir);
}

#[test]
fn extract_jwt_expiration_parses_exp() {
    let header = general_purpose::URL_SAFE_NO_PAD.encode(r#"{"alg":"HS256"}"#);
    let payload = general_purpose::URL_SAFE_NO_PAD.encode(r#"{"uid":1,"exp":1735689600}"#);
    let jwt = format!("{}.{}.sig", header, payload);

    let exp = extract_jwt_expiration(&jwt).unwrap();
    assert_eq!(exp.unix_timestamp(), 1735689600);
}

#[tokio::test]
async fn get_access_token_uses_cached_refresh_token_when_valid() {
    let server = MockServer::start().await;
    let cache_dir = unique_cache_dir();

    let client =
        Client::with_open_api_base("user", "pass", &server.uri(), &cache_dir, &server.uri());

    let initial_token = CachedToken {
        access_token: "old-access".to_string(),
        refresh_token: "cached-refresh-token".to_string(),
        expired_at: time::OffsetDateTime::now_utc() - time::Duration::hours(1),
    };
    client
        .write_token_to_cache_file(TOKEN_CACHE_FILE, &initial_token)
        .unwrap();

    Mock::given(method("GET"))
        .and(path("/123cloud/renewapi"))
        .and(query_param("refresh_ui", "cached-refresh-token"))
        .and(query_param("server_use", "true"))
        .and(query_param("driver_txt", "123cloud_oa"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "access_token": "new-access-token",
            "refresh_token": "new-refresh-token",
            "expires_in": 3600
        })))
        .expect(1)
        .mount(&server)
        .await;

    let token = client.get_access_token().await.unwrap();
    assert_eq!(token.access_token, "new-access-token");
    assert_eq!(token.refresh_token, "new-refresh-token");

    let _ = fs::remove_dir_all(cache_dir);
}

#[tokio::test]
async fn get_access_token_falls_back_to_reauthorize_when_refresh_fails() {
    let server = MockServer::start().await;
    let cache_dir = unique_cache_dir();

    let client = Client::with_open_api_base(
        "user123",
        "pass123",
        &server.uri(),
        &cache_dir,
        &server.uri(),
    );

    let initial_token = CachedToken {
        access_token: "old-access".to_string(),
        refresh_token: "invalid-refresh-token".to_string(),
        expired_at: time::OffsetDateTime::now_utc() - time::Duration::hours(1),
    };
    client
        .write_token_to_cache_file(TOKEN_CACHE_FILE, &initial_token)
        .unwrap();

    // 1. renewapi returns 500 (retried by reqwest_retry middleware)
    Mock::given(method("GET"))
        .and(path("/123cloud/renewapi"))
        .respond_with(ResponseTemplate::new(500).set_body_json(serde_json::json!({
            "text": "refresh token is invalid or expired"
        })))
        .mount(&server)
        .await;

    // 2. requests endpoint gives OAuth authorize URL
    let auth_url = format!(
        "{}/auth?client_id=cid123&redirect_uri={}/callback&scope=user:base&state=OpenList",
        server.uri(),
        server.uri()
    );
    Mock::given(method("GET"))
        .and(path("/123cloud/requests"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "text": auth_url
        })))
        .expect(1)
        .mount(&server)
        .await;

    // 3. Web login succeeds (123pan web login returns code 200 on success)
    Mock::given(method("POST"))
        .and(path("/api/user/sign_in"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 200,
            "message": "success",
            "data": { "token": "jwt-web-token" }
        })))
        .expect(1)
        .mount(&server)
        .await;

    // 4. OpenAPI authorize redirects to callback with code
    Mock::given(method("GET"))
        .and(path("/api/v1/oauth2/user/authorize"))
        .and(query_param("client_id", "cid123"))
        .and(query_param("accesstoken", "jwt-web-token"))
        .respond_with(ResponseTemplate::new(302).insert_header(
            "Location",
            format!("{}/callback?code=test_code&state=OpenList", server.uri()),
        ))
        .expect(1)
        .mount(&server)
        .await;

    // 5. Callback exchanges code and redirects to #<fragment>
    let callback_data = serde_json::json!({
        "access_token": "reauth-access-token",
        "refresh_token": "reauth-refresh-token",
    });
    let fragment = general_purpose::STANDARD.encode(callback_data.to_string());

    Mock::given(method("GET"))
        .and(path("/callback"))
        .and(query_param("code", "test_code"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("Location", format!("{}/#{}", server.uri(), fragment)),
        )
        .expect(1)
        .mount(&server)
        .await;

    let token = client.get_access_token().await.unwrap();
    assert_eq!(token.access_token, "reauth-access-token");
    assert_eq!(token.refresh_token, "reauth-refresh-token");

    let _ = fs::remove_dir_all(cache_dir);
}

#[tokio::test]
async fn list_dir_ids_returns_only_directories() {
    let server = MockServer::start().await;
    let client = client(&server).await;

    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param("parentFileId", "42"))
        .and(header("Platform", "open_platform"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": {
                "lastFileId": -1,
                "fileList": [
                    file_json(10, "Season 1", 1, 42),
                    file_json(11, "episode.mkv", 0, 42)
                ]
            }
        })))
        .mount(&server)
        .await;

    let result = client.list_dir_ids(42).await.unwrap();

    assert_eq!(result.len(), 1);
    assert_eq!(result.get("Season 1"), Some(&10));
}

#[tokio::test]
async fn list_paginates_until_last_file_id_is_terminal() {
    let server = MockServer::start().await;
    let client = client(&server).await;

    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param("parentFileId", "7"))
        .and(query_param("lastFileId", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": {
                "lastFileId": 50,
                "fileList": [file_json(10, "first", 1, 7)]
            }
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param("parentFileId", "7"))
        .and(query_param("lastFileId", "50"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": {
                "lastFileId": -1,
                "fileList": [file_json(11, "second", 0, 7)]
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let result = client.list(7).await.unwrap();

    assert_eq!(result.len(), 2);
    assert_eq!(result[0].file_name, "first");
    assert_eq!(result[1].file_name, "second");
}

#[tokio::test]
async fn list_stops_when_last_file_id_is_omitted() {
    let server = MockServer::start().await;
    let client = client(&server).await;

    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param("parentFileId", "8"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": {
                "fileList": [file_json(20, "only", 1, 8)]
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let result = client.list(8).await.unwrap();

    assert_eq!(result.len(), 1);
    assert_eq!(result[0].file_id, 20);
}

fn share_list_json(next: &str, files: Vec<serde_json::Value>) -> serde_json::Value {
    serde_json::json!({
        "code": 0,
        "message": "ok",
        "data": {
            "Next": next,
            "InfoList": files
        }
    })
}

#[tokio::test]
async fn list_share_files_collects_multiple_pages() {
    let server = MockServer::start().await;
    let client = client(&server).await;

    Mock::given(method("GET"))
        .and(path("/api/share/get"))
        .and(query_param("ShareKey", "share-key"))
        .and(query_param("SharePwd", "pwd"))
        .and(query_param("parentFileId", "9"))
        .and(query_param("Page", "1"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(share_list_json(
                "",
                (1..=100)
                    .map(|index| file_json(index, &format!("E{index:03}.avi"), 0, 9))
                    .collect(),
            )),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/share/get"))
        .and(query_param("ShareKey", "share-key"))
        .and(query_param("SharePwd", "pwd"))
        .and(query_param("parentFileId", "9"))
        .and(query_param("Page", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(share_list_json(
            "-1",
            vec![file_json(101, "E101.avi", 0, 9)],
        )))
        .expect(1)
        .mount(&server)
        .await;

    let result = client
        .list_share_files("share-key", "pwd", 9)
        .await
        .unwrap();

    assert_eq!(result.len(), 101);
    assert_eq!(result[0].file_name, "E001.avi");
    assert_eq!(result[99].file_name, "E100.avi");
    assert_eq!(result[100].file_name, "E101.avi");
}

#[tokio::test]
async fn list_share_files_stops_when_next_is_terminal() {
    let server = MockServer::start().await;
    let client = client(&server).await;

    Mock::given(method("GET"))
        .and(path("/api/share/get"))
        .and(query_param("ShareKey", "share-key"))
        .and(query_param("parentFileId", "9"))
        .and(query_param("Page", "1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(share_list_json("-1", vec![file_json(10, "only.avi", 0, 9)])),
        )
        .expect(1)
        .mount(&server)
        .await;

    let result = client.list_share_files("share-key", "", 9).await.unwrap();

    assert_eq!(result.len(), 1);
    assert_eq!(result[0].file_name, "only.avi");
}

#[tokio::test]
async fn get_download_url_returns_url() {
    let server = MockServer::start().await;
    let client = client(&server).await;

    Mock::given(method("GET"))
        .and(path("/api/v1/file/download_info"))
        .and(query_param("fileId", "99"))
        .and(header("Platform", "open_platform"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": {
                "downloadUrl": "https://cdn.example.com/download/movie.mkv"
            }
        })))
        .mount(&server)
        .await;

    let result = client.get_download_url(99).await.unwrap();

    assert_eq!(result, "https://cdn.example.com/download/movie.mkv");
}

#[tokio::test]
async fn get_download_url_returns_error_when_url_is_empty() {
    let server = MockServer::start().await;
    let client = client(&server).await;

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

    let error = client.get_download_url(99).await.unwrap_err();

    match error {
        RequestError::Other(message) => {
            assert!(message.contains("empty download url"));
        }
        other => panic!("expected request error, got {other:?}"),
    }
}

#[tokio::test]
async fn get_file_id_by_path_returns_matching_file_id() {
    let server = MockServer::start().await;
    let client = client(&server).await;

    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param("searchData", "movie.mkv"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": {
                "lastFileId": -1,
                "fileList": [
                    file_json(30, "movie.mkv", 0, 20)
                ]
            }
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/file/infos"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": {
                "fileList": [
                    {"fileId": 20, "filename": "Season 1", "size": 0, "etag": "e20", "parentFileID": 10},
                    {"fileId": 10, "filename": "Shows", "size": 0, "etag": "e10", "parentFileID": 0}
                ]
            }
        })))
        .mount(&server)
        .await;

    let result = client
        .get_file_id_by_path("/Shows/Season 1/movie.mkv")
        .await
        .unwrap();

    assert_eq!(result, Some(30));
}

#[tokio::test]
async fn search_dirs_with_paths_returns_resolved_human_paths() {
    let server = MockServer::start().await;
    let client = client(&server).await;

    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param("searchData", "breaking"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": {
                "lastFileId": -1,
                "fileList": [
                    file_json(30, "Breaking Bad (2008) {tmdb-1396}", 1, 20)
                ]
            }
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/file/infos"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": {
                "fileList": [
                    {"fileId": 30, "filename": "Breaking Bad (2008) {tmdb-1396}", "size": 0, "etag": "e30", "parentFileID": 20},
                    {"fileId": 20, "filename": "电视剧", "size": 0, "etag": "e20", "parentFileID": 10},
                    {"fileId": 10, "filename": "remote", "size": 0, "etag": "e10", "parentFileID": 0}
                ]
            }
        })))
        .mount(&server)
        .await;

    let result = client.search_dirs_with_paths("breaking").await.unwrap();

    assert_eq!(
        result,
        vec![SearchPathFile {
            file_id: 30,
            file_name: "Breaking Bad (2008) {tmdb-1396}".to_string(),
            is_dir: true,
            path: "/remote/电视剧/Breaking Bad (2008) {tmdb-1396}".to_string(),
        }]
    );
}

#[tokio::test]
async fn search_dirs_with_paths_skips_non_dirs() {
    let server = MockServer::start().await;
    let client = client(&server).await;

    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param("searchData", "breaking"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": {
                "lastFileId": -1,
                "fileList": [
                    file_json(30, "Breaking Bad (2008) {tmdb-1396}", 1, 20),
                    file_json(31, "Breaking Bad (2008) {tmdb-1396}.mkv", 0, 20)
                ]
            }
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/file/infos"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": {
                "fileList": [
                    {"fileId": 30, "filename": "Breaking Bad (2008) {tmdb-1396}", "size": 0, "etag": "e30", "parentFileID": 20},
                    {"fileId": 20, "filename": "电视剧", "size": 0, "etag": "e20", "parentFileID": 10},
                    {"fileId": 10, "filename": "remote", "size": 0, "etag": "e10", "parentFileID": 0}
                ]
            }
        })))
        .mount(&server)
        .await;

    let result = client.search_dirs_with_paths("breaking").await.unwrap();

    assert_eq!(result.len(), 1);
    assert!(result[0].is_dir);
    assert_eq!(result[0].file_id, 30);
}

#[tokio::test]
async fn reauthorize_fails_when_web_login_fails() {
    let server = MockServer::start().await;
    let cache_dir = unique_cache_dir();

    let client = Client::with_open_api_base(
        "user123",
        "wrong_pass",
        &server.uri(),
        &cache_dir,
        &server.uri(),
    );

    let auth_url = format!(
        "{}/auth?client_id=cid123&redirect_uri={}/callback&scope=user:base&state=OpenList",
        server.uri(),
        server.uri()
    );
    Mock::given(method("GET"))
        .and(path("/123cloud/requests"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "text": auth_url
        })))
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/api/user/sign_in"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 1,
            "message": "账号或密码错误"
        })))
        .mount(&server)
        .await;

    let err = client.get_access_token().await.unwrap_err();
    match err {
        RequestError::Other(msg) => {
            assert!(msg.contains("123pan web login failed"));
            assert!(msg.contains("账号或密码错误"));
        }
        other => panic!("expected RequestError::Other, got {other:?}"),
    }

    let _ = fs::remove_dir_all(cache_dir);
}

#[tokio::test]
async fn reauthorize_fails_when_callback_returns_error_message() {
    let server = MockServer::start().await;
    let cache_dir = unique_cache_dir();

    let client = Client::with_open_api_base(
        "user123",
        "pass123",
        &server.uri(),
        &cache_dir,
        &server.uri(),
    );

    let auth_url = format!(
        "{}/auth?client_id=cid123&redirect_uri={}/callback&scope=user:base&state=OpenList",
        server.uri(),
        server.uri()
    );
    Mock::given(method("GET"))
        .and(path("/123cloud/requests"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "text": auth_url
        })))
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/api/user/sign_in"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "token": "jwt-token" }
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/v1/oauth2/user/authorize"))
        .respond_with(ResponseTemplate::new(302).insert_header(
            "Location",
            format!("{}/callback?code=err_code&state=OpenList", server.uri()),
        ))
        .mount(&server)
        .await;

    let callback_err_data = serde_json::json!({
        "message_err": "授权失败：用户取消",
    });
    let fragment = general_purpose::STANDARD.encode(callback_err_data.to_string());

    Mock::given(method("GET"))
        .and(path("/callback"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("Location", format!("{}/#{}", server.uri(), fragment)),
        )
        .mount(&server)
        .await;

    let err = client.get_access_token().await.unwrap_err();
    match err {
        RequestError::Other(msg) => {
            assert!(msg.contains("123pan oauth authorization failed"));
            assert!(msg.contains("授权失败：用户取消"));
        }
        other => panic!("expected RequestError::Other, got {other:?}"),
    }

    let _ = fs::remove_dir_all(cache_dir);
}

#[tokio::test]
async fn concurrent_get_token_only_fetches_once() {
    let server = MockServer::start().await;
    let cache_dir = unique_cache_dir();

    let client = Client::with_open_api_base(
        "user123",
        "pass123",
        &server.uri(),
        &cache_dir,
        &server.uri(),
    );

    // Mock requests endpoint
    let auth_url = format!(
        "{}/auth?client_id=cid123&redirect_uri={}/callback&scope=user:base&state=OpenList",
        server.uri(),
        server.uri()
    );
    Mock::given(method("GET"))
        .and(path("/123cloud/requests"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "text": auth_url
        })))
        .expect(1)
        .mount(&server)
        .await;

    // Mock web login
    Mock::given(method("POST"))
        .and(path("/api/user/sign_in"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "token": "jwt-token" }
        })))
        .expect(1)
        .mount(&server)
        .await;

    // Mock authorize
    Mock::given(method("GET"))
        .and(path("/api/v1/oauth2/user/authorize"))
        .respond_with(ResponseTemplate::new(302).insert_header(
            "Location",
            format!("{}/callback?code=code123&state=OpenList", server.uri()),
        ))
        .expect(1)
        .mount(&server)
        .await;

    // Mock callback
    let callback_data = serde_json::json!({
        "access_token": "concurrent-access-token",
        "refresh_token": "concurrent-refresh-token",
    });
    let fragment = general_purpose::STANDARD.encode(callback_data.to_string());

    Mock::given(method("GET"))
        .and(path("/callback"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("Location", format!("{}/#{}", server.uri(), fragment)),
        )
        .expect(1)
        .mount(&server)
        .await;

    // Spawn 20 concurrent tasks
    let mut handles = Vec::new();
    for _ in 0..20 {
        let c = client.clone();
        handles.push(tokio::spawn(async move { c.get_token().await }));
    }

    for handle in handles {
        let res = handle.await.unwrap();
        assert_eq!(res.unwrap(), "concurrent-access-token");
    }

    let _ = fs::remove_dir_all(cache_dir);
}

#[tokio::test]
async fn get_access_token_reauthorizes_when_cache_file_is_corrupted() {
    let server = MockServer::start().await;
    let cache_dir = unique_cache_dir();

    let client = Client::with_open_api_base(
        "user123",
        "pass123",
        &server.uri(),
        &cache_dir,
        &server.uri(),
    );

    // Write corrupted JSON to cache file
    fs::create_dir_all(&cache_dir).unwrap();
    fs::write(
        format!("{}/{}", cache_dir, TOKEN_CACHE_FILE),
        "invalid json content {{",
    )
    .unwrap();

    let auth_url = format!(
        "{}/auth?client_id=cid123&redirect_uri={}/callback&scope=user:base&state=OpenList",
        server.uri(),
        server.uri()
    );
    Mock::given(method("GET"))
        .and(path("/123cloud/requests"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "text": auth_url
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/api/user/sign_in"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "token": "jwt-token" }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/api/v1/oauth2/user/authorize"))
        .respond_with(ResponseTemplate::new(302).insert_header(
            "Location",
            format!("{}/callback?code=test_code&state=OpenList", server.uri()),
        ))
        .expect(1)
        .mount(&server)
        .await;

    let callback_data = serde_json::json!({
        "access_token": "recovered-access-token",
        "refresh_token": "recovered-refresh-token",
    });
    let fragment = general_purpose::STANDARD.encode(callback_data.to_string());

    Mock::given(method("GET"))
        .and(path("/callback"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("Location", format!("{}/#{}", server.uri(), fragment)),
        )
        .expect(1)
        .mount(&server)
        .await;

    let token = client.get_access_token().await.unwrap();
    assert_eq!(token.access_token, "recovered-access-token");
    assert_eq!(token.refresh_token, "recovered-refresh-token");

    let _ = fs::remove_dir_all(cache_dir);
}

#[tokio::test]
async fn identity_differs_clone_with_password_detach_and_clone_fresh() {
    let server = MockServer::start().await;
    let cache_dir = unique_cache_dir();

    let client = Client::with_open_api_base(
        "alice",
        "pass-1",
        &format!("{}/", server.uri()),
        &cache_dir,
        &format!("{}/", server.uri()),
    );
    assert!(!client.identity_differs(" alice ", &server.uri()));
    assert!(!client.identity_differs("alice", &format!("{}/", server.uri())));
    assert!(client.identity_differs("bob", &server.uri()));
    assert!(client.identity_differs("alice", "https://other-auth.example.com"));

    // Seed disk + memory token cache
    let cached = CachedToken {
        access_token: "alice-token".to_string(),
        refresh_token: "alice-refresh".to_string(),
        expired_at: time::OffsetDateTime::now_utc() + time::Duration::hours(1),
    };
    client
        .write_token_to_cache_file(TOKEN_CACHE_FILE, &cached)
        .unwrap();
    client
        .set_token_for_test(
            "alice-token",
            time::OffsetDateTime::now_utc() + time::Duration::hours(1),
        )
        .await;

    let cache_file = Path::new(&cache_dir).join(TOKEN_CACHE_FILE);
    assert!(cache_file.exists());

    // clone_with_password keeps cached disk + memory token while isolating in-flight credentials
    let pw_updated = client.clone_with_password("pass-2");
    assert!(!pw_updated.identity_differs("alice", &server.uri()));
    assert_eq!(client.credentials.password, "pass-1");
    assert_eq!(pw_updated.credentials.password, "pass-2");
    assert!(cache_file.exists());
    assert_eq!(pw_updated.get_token().await.unwrap(), "alice-token");
    assert_eq!(client.get_token().await.unwrap(), "alice-token");

    // Detach removes disk cache immediately while keeping in-memory token for in-flight snapshot
    client.detach_token_cache().await;
    assert!(!cache_file.exists());
    assert_eq!(client.get_token().await.unwrap(), "alice-token");

    // Expired detached client re-authorizes in memory ONLY and does NOT write to disk cache
    client
        .set_token_for_test(
            "expired",
            time::OffsetDateTime::now_utc() - time::Duration::minutes(10),
        )
        .await;
    let auth_url = format!(
        "{}/auth?client_id=cid&redirect_uri={}/callback&scope=user:base&state=OpenList",
        server.uri(),
        server.uri()
    );
    Mock::given(method("GET"))
        .and(path("/123cloud/requests"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "text": auth_url
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/user/sign_in"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "token": "jwt-alice" }
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/oauth2/user/authorize"))
        .respond_with(ResponseTemplate::new(302).insert_header(
            "Location",
            format!("{}/callback?code=c1&state=OpenList", server.uri()),
        ))
        .expect(1)
        .mount(&server)
        .await;
    let fragment = general_purpose::STANDARD.encode(
        serde_json::json!({
            "access_token": "alice-inflight-token",
            "refresh_token": "alice-inflight-rt",
        })
        .to_string(),
    );
    Mock::given(method("GET"))
        .and(path("/callback"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("Location", format!("{}/#{}", server.uri(), fragment)),
        )
        .expect(1)
        .mount(&server)
        .await;

    assert_eq!(client.get_token().await.unwrap(), "alice-inflight-token");
    assert!(
        !cache_file.exists(),
        "detached client must not write back to disk cache"
    );

    // Fresh client inherits open_api_base/cache_dir but starts with empty token & persist=true
    let fresh = client.clone_fresh_with_credentials("bob", "bob-pass", &server.uri());
    assert!(!fresh.identity_differs("bob", &server.uri()));
    assert!(fresh.token.read().await.is_none());

    let _ = fs::remove_dir_all(cache_dir);
}

#[tokio::test]
async fn inspect_auth_state_covers_unconfigured_unauthorized_authorized_expired_and_corrupt() {
    let cache_dir = unique_cache_dir();

    // Unconfigured without token
    let unconfigured = Client::new("", "", "", &cache_dir);
    let state = unconfigured.inspect_auth_state().await;
    assert!(!state.credentials_configured);
    assert!(!state.access_token_present);
    assert!(!state.has_refresh_token);
    assert!(!state.is_expired);
    assert!(state.expires_at.is_none());

    // Configured without token (unauthorized)
    let unauthorized = Client::new("alice", "secret-pw", "", &cache_dir);
    let state = unauthorized.inspect_auth_state().await;
    assert!(state.credentials_configured);
    assert!(!state.access_token_present);
    assert!(!state.has_refresh_token);
    assert!(!state.is_expired);

    // Corrupt JSON cache file treated gracefully as unauthorized
    fs::create_dir_all(&cache_dir).unwrap();
    fs::write(Path::new(&cache_dir).join(TOKEN_CACHE_FILE), "{not-json").unwrap();
    let state = unauthorized.inspect_auth_state().await;
    assert!(!state.access_token_present);

    // Empty access_token with refresh_token
    unauthorized
        .write_token_to_cache_file(
            TOKEN_CACHE_FILE,
            &CachedToken {
                access_token: String::new(),
                refresh_token: "rt-only".to_owned(),
                expired_at: time::OffsetDateTime::now_utc() + time::Duration::hours(1),
            },
        )
        .unwrap();
    let state = unauthorized.inspect_auth_state().await;
    assert!(!state.access_token_present);
    assert!(state.has_refresh_token);

    // Authorized disk token (with refresh_token)
    let future_exp = time::OffsetDateTime::now_utc() + time::Duration::hours(2);
    unauthorized
        .write_token_to_cache_file(
            TOKEN_CACHE_FILE,
            &CachedToken {
                access_token: "disk-valid-token".to_owned(),
                refresh_token: "disk-rt".to_owned(),
                expired_at: future_exp,
            },
        )
        .unwrap();
    let state = unauthorized.inspect_auth_state().await;
    assert!(state.credentials_configured);
    assert!(state.access_token_present);
    assert!(state.has_refresh_token);
    assert!(!state.is_expired);
    assert_eq!(
        state.expires_at.map(|dt| dt.unix_timestamp()),
        Some(future_exp.unix_timestamp())
    );

    // Expired token in memory (when no valid disk token exists)
    unauthorized.clear_token_cache().await.unwrap();
    let past_exp = time::OffsetDateTime::now_utc() - time::Duration::minutes(5);
    unauthorized
        .set_token_for_test("expired-mem-tok", past_exp)
        .await;
    let state = unauthorized.inspect_auth_state().await;
    assert!(state.access_token_present);
    assert!(!state.has_refresh_token);
    assert!(state.is_expired);

    let _ = fs::remove_dir_all(cache_dir);
}

#[tokio::test]
async fn refresh_and_callback_errors_never_leak_tokens_or_password() {
    let server = MockServer::start().await;
    let cache_dir = unique_cache_dir();

    let client = Client::with_open_api_base(
        "alice",
        "super-secret-password-999",
        &server.uri(),
        &cache_dir,
        &server.uri(),
    );
    client
        .write_token_to_cache_file(
            TOKEN_CACHE_FILE,
            &CachedToken {
                access_token: "expired-at-secret-111".to_owned(),
                refresh_token: "refresh-token-secret-222".to_owned(),
                expired_at: time::OffsetDateTime::now_utc() - time::Duration::hours(1),
            },
        )
        .unwrap();

    // Failing renewapi includes status 400 and raw query string in http layer; pan123 must redact it
    Mock::given(method("GET"))
        .and(path("/123cloud/renewapi"))
        .respond_with(ResponseTemplate::new(400).set_body_string("bad refresh"))
        .mount(&server)
        .await;

    let err = client
        .refresh_token_via_auth_server(&server.uri(), "refresh-token-secret-222")
        .await
        .unwrap_err();
    let msg = err.to_string();
    assert!(
        !msg.contains("refresh-token-secret-222"),
        "leaked rt: {msg}"
    );
    assert!(msg.contains("refresh_ui=[REDACTED]"), "msg: {msg}");

    // Invalid callback fragment json must not echo raw decoded payload containing secrets
    let bad_fragment = general_purpose::STANDARD
        .encode(r#"{"access_token":"jwt-secret-333","refresh_token":"rt-secret-444","broken":"#);
    let err = decode_callback_fragment(&bad_fragment).unwrap_err();
    let msg = err.to_string();
    assert!(
        !msg.contains("jwt-secret-333"),
        "leaked access_token: {msg}"
    );
    assert!(
        !msg.contains("rt-secret-444"),
        "leaked refresh_token: {msg}"
    );

    // mask_token never exposes short tokens verbatim
    assert_eq!(mask_token("short-secret-token"), "***");
    assert_eq!(mask_token("   "), "(empty)");
    assert_eq!(
        mask_token("abcdefghijklmnopqrstuvwxyz123456"),
        "abcdefgh...123456"
    );

    let sanitized = client
        .redact_sensitive("failed using super-secret-password-999 and refresh-token-secret-222")
        .await;
    assert!(!sanitized.contains("super-secret-password-999"));
    assert!(!sanitized.contains("refresh-token-secret-222"));

    // Expired memory token yields to newer valid disk cache written by CLI,
    // and unconfigured reauthorize fails fast without contacting /123cloud/requests.
    client
        .set_token_for_test(
            "expired-in-mem",
            time::OffsetDateTime::now_utc() - time::Duration::minutes(10),
        )
        .await;
    client
        .write_token_to_cache_file(
            TOKEN_CACHE_FILE,
            &CachedToken {
                access_token: "fresh-disk-token".to_owned(),
                refresh_token: "fresh-disk-rt".to_owned(),
                expired_at: time::OffsetDateTime::now_utc() + time::Duration::hours(2),
            },
        )
        .unwrap();
    let recovered = client.inspect_auth_state().await;
    assert!(recovered.access_token_present);
    assert!(!recovered.is_expired);
    assert!(recovered.has_refresh_token);

    let mock_unconf = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/123cloud/requests"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&mock_unconf)
        .await;
    let empty_creds =
        Client::with_open_api_base("", "", &mock_unconf.uri(), &cache_dir, &mock_unconf.uri());
    empty_creds.clear_token_cache().await.unwrap();
    let err = empty_creds.get_token().await.unwrap_err();
    assert!(matches!(err, RequestError::BadRequest(_)));
    mock_unconf.verify().await;

    let _ = fs::remove_dir_all(cache_dir);
}
