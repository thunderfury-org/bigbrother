use std::{
    fs,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use crate::common::*;

#[tokio::test]
async fn pan123_drive_auth_end_to_end_lifecycle_test_reauthorize_cache_clear_and_reload() {
    use wiremock::{
        Mock, MockServer, Request, Respond, ResponseTemplate,
        matchers::{header, method, path, query_param_is_missing},
    };

    let data_dir = TempServerDataDir::new();
    let auth_mock = MockServer::start().await;
    let open_api = MockServer::start().await;

    let console_port = free_port();
    let media_port = free_port();
    let token_file = data_dir
        .path()
        .join("cache/drives/pan123-main/open_api_token.json");

    data_dir.write_config(&format!(
        r#"
console:
  enable: true
  host: "127.0.0.1"
  port: {console_port}
sources:
  telegram:
    enabled: false
    bot_token: ""
    user_id: 0
drives:
  - id: "pan123-main"
    name: "主 123 网盘"
    provider: pan123
    enabled: true
    priority: 100
    remote_path: "/Media"
    username: ""
    password: ""
    auth_server_base_url: "{}"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
"#,
        auth_mock.uri(),
        data_dir.path().join("local").display()
    ));

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        bigbrother::EndpointOverrides {
            pan123_base_url: Some(open_api.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;

    // 1. Unconfigured initial state
    let init_status: serde_json::Value = client
        .get(format!("{console_base}/api/drives/pan123-main/auth"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(init_status["credentials_configured"], false);
    assert_eq!(init_status["status"], "unconfigured");
    assert_eq!(init_status["has_refresh_token"], false);
    assert!(init_status["expires_at"].is_null());
    assert!(init_status["last_check"].is_null());

    // Reauthorize fails honestly with 400 when unconfigured
    let unconf_resp = client
        .post(format!(
            "{console_base}/api/drives/pan123-main/auth/reauthorize"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(unconf_resp.status(), reqwest::StatusCode::BAD_REQUEST);
    let unconf_json: serde_json::Value = unconf_resp.json().await.unwrap();
    assert_eq!(unconf_json["drive_auth"]["status"], "unconfigured");
    assert_eq!(unconf_json["drive_auth"]["last_check"]["ok"], false);
    assert_eq!(
        unconf_json["drive_auth"]["last_check"]["action"],
        "reauthorize"
    );

    // 2. Save credentials -> reloads credentials WITHOUT triggering OAuth login,
    //    and clears previous last_check feedback via DriveAuthReloadHandler.
    mount_pan123_oauth_flow(
        &auth_mock,
        &open_api,
        Pan123OauthMock {
            client_id: "cid-1",
            expected_username: "alice",
            access_token: "e2e-token-1",
            refresh_token: "e2e-rt-1",
            expected_calls: 1,
            sign_in_expected_calls: Some(1),
        },
    )
    .await;

    let save_resp = client
        .put(format!("{console_base}/api/drives/pan123-main"))
        .json(&serde_json::json!({
            "name": "主 123 网盘",
            "provider": "pan123",
            "enabled": true,
            "priority": 100,
            "remote_path": "/Media",
            "username": "alice",
            "password": { "action": "set", "value": "pw" },
            "auth_server_base_url": auth_mock.uri()
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(save_resp.status(), reqwest::StatusCode::OK);
    assert!(
        auth_mock.received_requests().await.unwrap().is_empty(),
        "saving credentials must NOT automatically trigger external login"
    );

    let after_save: serde_json::Value = client
        .get(format!("{console_base}/api/drives/pan123-main/auth"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(after_save["credentials_configured"], true);
    assert_eq!(after_save["status"], "unauthorized");
    assert!(after_save["last_check"].is_null());

    // 3. First test_connection issues token-1, lists root, caches token, warms dir cache via /api/media-dirs
    let root_calls = Arc::new(AtomicUsize::new(0));
    struct E2eListResponder {
        root_calls: Arc<AtomicUsize>,
    }
    impl Respond for E2eListResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let parent = request
                .url
                .query_pairs()
                .find(|(k, _)| k == "parentFileId")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let list = if parent == "0" {
                self.root_calls.fetch_add(1, Ordering::SeqCst);
                vec![serde_json::json!({
                    "fileId": 100,
                    "filename": "Media",
                    "type": 1,
                    "size": 0,
                    "etag": "e-root",
                    "parentFileId": 0,
                    "trashed": 0
                })]
            } else if parent == "100" {
                vec![serde_json::json!({
                    "fileId": 101,
                    "filename": "Movie (2025) {tmdb-1}",
                    "type": 1,
                    "size": 0,
                    "etag": "e-child",
                    "parentFileId": 100,
                    "trashed": 0
                })]
            } else {
                Vec::new()
            };
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": { "lastFileId": -1, "fileList": list }
            }))
        }
    }

    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param_is_missing("searchData"))
        .and(header("Authorization", "Bearer e2e-token-1"))
        .respond_with(E2eListResponder {
            root_calls: root_calls.clone(),
        })
        .mount(&open_api)
        .await;

    let test1_resp = client
        .post(format!("{console_base}/api/drives/pan123-main/auth/test"))
        .send()
        .await
        .unwrap();
    assert_eq!(test1_resp.status(), reqwest::StatusCode::OK);
    let test1_body = test1_resp.text().await.unwrap();
    assert!(!test1_body.contains("e2e-token-1"));
    assert!(!test1_body.contains("e2e-rt-1"));
    let test1_json: serde_json::Value = serde_json::from_str(&test1_body).unwrap();
    assert_eq!(test1_json["status"], "authorized");
    assert_eq!(test1_json["has_refresh_token"], true);
    assert!(test1_json["expires_at"].is_string());
    assert_eq!(test1_json["last_check"]["action"], "test");
    assert_eq!(test1_json["last_check"]["ok"], true);
    assert_eq!(test1_json["last_check"]["root_entry_count"], 1);
    assert!(
        fs::read_to_string(&token_file)
            .unwrap()
            .contains("e2e-token-1")
    );

    // Second test reuses cached token without hitting OAuth again (expected_calls=1 still holds!)
    let test2_resp = client
        .post(format!("{console_base}/api/drives/pan123-main/auth/test"))
        .send()
        .await
        .unwrap();
    assert_eq!(test2_resp.status(), reqwest::StatusCode::OK);
    assert_eq!(root_calls.load(Ordering::SeqCst), 2);

    // Warm dir cache via library sync -> queries /Media (parent=100)
    run_library_sync_to_completion(&client, &console_base).await;
    assert_eq!(root_calls.load(Ordering::SeqCst), 3);

    auth_mock.verify().await;
    auth_mock.reset().await;
    open_api.reset().await;

    // 4. Clear token cache -> deletes disk token file & clears dir cache, preserves credentials in config.yaml
    let clear_resp = client
        .post(format!(
            "{console_base}/api/drives/pan123-main/auth/cache/clear"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(clear_resp.status(), reqwest::StatusCode::OK);
    let clear_json: serde_json::Value = clear_resp.json().await.unwrap();
    assert_eq!(clear_json["credentials_configured"], true);
    assert_eq!(clear_json["status"], "unauthorized");
    assert_eq!(clear_json["has_refresh_token"], false);
    assert!(clear_json["expires_at"].is_null());
    assert!(clear_json["last_check"].is_null());
    assert!(
        !token_file.exists(),
        "cache/drives/pan123-main/open_api_token.json must be deleted"
    );
    let config_yaml = fs::read_to_string(data_dir.path().join("config/config.yaml")).unwrap();
    assert!(config_yaml.contains("alice"));
    assert!(config_yaml.contains("password: pw"));

    // 5. Force reauthorize issues fresh token-2 and resets dir cache verification
    mount_pan123_oauth_flow(
        &auth_mock,
        &open_api,
        Pan123OauthMock {
            client_id: "cid-2",
            expected_username: "alice",
            access_token: "e2e-token-2",
            refresh_token: "e2e-rt-2",
            expected_calls: 1,
            sign_in_expected_calls: Some(1),
        },
    )
    .await;
    let root_calls_after_clear = Arc::new(AtomicUsize::new(0));
    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param_is_missing("searchData"))
        .and(header("Authorization", "Bearer e2e-token-2"))
        .respond_with(E2eListResponder {
            root_calls: root_calls_after_clear.clone(),
        })
        .mount(&open_api)
        .await;

    let reauth_resp = client
        .post(format!(
            "{console_base}/api/drives/pan123-main/auth/reauthorize"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(reauth_resp.status(), reqwest::StatusCode::OK);
    let reauth_json: serde_json::Value = reauth_resp.json().await.unwrap();
    assert_eq!(reauth_json["status"], "authorized");
    assert_eq!(reauth_json["last_check"]["action"], "reauthorize");
    assert_eq!(reauth_json["last_check"]["ok"], true);
    assert!(
        fs::read_to_string(&token_file)
            .unwrap()
            .contains("e2e-token-2")
    );
    assert_eq!(root_calls_after_clear.load(Ordering::SeqCst), 1);

    // Confirm PanLibraryGateway dir cache was cleared too: library sync re-queries root (parent 0 -> count becomes 2)
    run_library_sync_to_completion(&client, &console_base).await;
    assert_eq!(
        root_calls_after_clear.load(Ordering::SeqCst),
        2,
        "dir cache must have been cleared by clear_cache/reauthorize"
    );

    auth_mock.verify().await;
    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn pan123_drive_auth_expired_refresh_and_secret_redacted_failures() {
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{header, method, path, query_param},
    };

    let data_dir = TempServerDataDir::new();
    let auth_mock = MockServer::start().await;
    let open_api = MockServer::start().await;

    let console_port = free_port();
    let media_port = free_port();
    let token_file = data_dir
        .path()
        .join("cache/drives/pan123-main/open_api_token.json");
    fs::create_dir_all(token_file.parent().unwrap()).unwrap();
    fs::write(
        &token_file,
        serde_json::json!({
            "token": "seed-expired-token",
            "refresh_token": "seed-rt-secret-777",
            "expire": "2020-01-01T00:00:00Z"
        })
        .to_string(),
    )
    .unwrap();

    data_dir.write_config(&format!(
        r#"
console:
  enable: true
  host: "127.0.0.1"
  port: {console_port}
sources:
  telegram:
    enabled: false
    bot_token: ""
    user_id: 0
drives:
  - id: "pan123-main"
    name: "主 123 网盘"
    provider: pan123
    enabled: true
    priority: 100
    remote_path: "/Media"
    username: "bob"
    password: "bob-password-secret-888"
    auth_server_base_url: "{}"
media:
  server:
    host: "127.0.0.1"
    port: {media_port}
"#,
        auth_mock.uri()
    ));

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        bigbrother::EndpointOverrides {
            pan123_base_url: Some(open_api.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;

    // 1. Expired disk token surfaced accurately
    let expired_status: serde_json::Value = client
        .get(format!("{console_base}/api/drives/pan123-main/auth"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(expired_status["credentials_configured"], true);
    assert_eq!(expired_status["status"], "expired");
    assert_eq!(expired_status["has_refresh_token"], true);
    assert_eq!(expired_status["expires_at"], "2020-01-01T00:00:00Z");

    // 2. Test connection renews via /123cloud/renewapi and calls OpenAPI root list
    Mock::given(method("GET"))
        .and(path("/123cloud/renewapi"))
        .and(query_param("refresh_ui", "seed-rt-secret-777"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "access_token": "renewed-token-secret-999",
            "refresh_token": "renewed-rt-secret-999",
            "expires_in": 3600
        })))
        .expect(1)
        .mount(&auth_mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(header("Authorization", "Bearer renewed-token-secret-999"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 0,
            "message": "ok",
            "data": { "lastFileId": -1, "fileList": [] }
        })))
        .expect(1)
        .mount(&open_api)
        .await;

    let renew_resp = client
        .post(format!("{console_base}/api/drives/pan123-main/auth/test"))
        .send()
        .await
        .unwrap();
    assert_eq!(renew_resp.status(), reqwest::StatusCode::OK);
    let renew_body = renew_resp.text().await.unwrap();
    assert!(!renew_body.contains("renewed-token-secret-999"));
    assert!(!renew_body.contains("renewed-rt-secret-999"));
    let renew_json: serde_json::Value = serde_json::from_str(&renew_body).unwrap();
    assert_eq!(renew_json["status"], "authorized");
    assert_eq!(renew_json["last_check"]["ok"], true);
    auth_mock.verify().await;
    open_api.verify().await;

    // 3. Reauthorize failure when web login fails (echoing password upstream must STILL be redacted!)
    auth_mock.reset().await;
    open_api.reset().await;
    let auth_url = format!(
        "{}/auth?client_id=cid&redirect_uri={}/callback&scope=user:base&state=OpenList",
        auth_mock.uri(),
        auth_mock.uri()
    );
    Mock::given(method("GET"))
        .and(path("/123cloud/requests"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "text": auth_url
        })))
        .mount(&auth_mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/user/sign_in"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "code": 500,
            "message": "invalid password bob-password-secret-888 for bob"
        })))
        .mount(&open_api)
        .await;

    let fail_resp = client
        .post(format!(
            "{console_base}/api/drives/pan123-main/auth/reauthorize"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(fail_resp.status(), reqwest::StatusCode::BAD_GATEWAY);
    let fail_body = fail_resp.text().await.unwrap();
    assert!(
        !fail_body.contains("bob-password-secret-888"),
        "password must never appear in HTTP error body: {fail_body}"
    );
    assert!(!fail_body.contains("renewed-token-secret-999"));
    assert!(!fail_body.contains("renewed-rt-secret-999"));
    let fail_json: serde_json::Value = serde_json::from_str(&fail_body).unwrap();
    assert_eq!(fail_json["drive_auth"]["last_check"]["ok"], false);
    assert_eq!(
        fail_json["drive_auth"]["last_check"]["action"],
        "reauthorize"
    );
    assert!(
        fail_json["drive_auth"]["last_check"]["error"]
            .as_str()
            .unwrap()
            .contains("[REDACTED]"),
        "sanitized error should retain context with redaction: {fail_body}"
    );

    let persisted_err_status: serde_json::Value = client
        .get(format!("{console_base}/api/drives/pan123-main/auth"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(persisted_err_status["last_check"]["ok"], false);
    assert_eq!(persisted_err_status["last_check"]["action"], "reauthorize");

    shutdown_test_server(trigger_tx, server_task).await;
}

#[tokio::test]
async fn multi_drive_pan123_token_caches_and_auth_endpoints_are_isolated() {
    use wiremock::{
        Mock, MockServer, Request, Respond, ResponseTemplate,
        matchers::{header, method, path, query_param_is_missing},
    };

    let data_dir = TempServerDataDir::new();
    let auth_a = MockServer::start().await;
    let auth_b = MockServer::start().await;
    let open_api = MockServer::start().await;

    let console_port = free_port();
    let media_port = free_port();
    let token_a = data_dir
        .path()
        .join("cache/drives/pan123-a/open_api_token.json");
    let token_b = data_dir
        .path()
        .join("cache/drives/pan123-b/open_api_token.json");

    data_dir.write_config(&format!(
        r#"
console:
  enable: true
  host: "127.0.0.1"
  port: {console_port}
sources:
  telegram:
    enabled: false
    bot_token: ""
    user_id: 0
drives:
  - id: "pan123-a"
    name: "Pan123 Account A"
    provider: pan123
    enabled: true
    priority: 10
    remote_path: "/lib-a"
    username: "alice"
    password: "pw"
    auth_server_base_url: "{}"
  - id: "pan123-b"
    name: "Pan123 Account B"
    provider: pan123
    enabled: true
    priority: 20
    remote_path: "/lib-b"
    username: "bob"
    password: "pw"
    auth_server_base_url: "{}"
media:
  local_path: "{}"
  server:
    host: "127.0.0.1"
    port: {media_port}
"#,
        auth_a.uri(),
        auth_b.uri(),
        data_dir.path().join("local").display()
    ));

    mount_pan123_oauth_flow(
        &auth_a,
        &open_api,
        Pan123OauthMock {
            client_id: "cid-a",
            expected_username: "alice",
            access_token: "token-a",
            refresh_token: "rt-a",
            expected_calls: 1,
            sign_in_expected_calls: Some(1),
        },
    )
    .await;
    mount_pan123_oauth_flow(
        &auth_b,
        &open_api,
        Pan123OauthMock {
            client_id: "cid-b",
            expected_username: "bob",
            access_token: "token-b",
            refresh_token: "rt-b",
            expected_calls: 1,
            sign_in_expected_calls: Some(1),
        },
    )
    .await;

    struct TokenScopedRootResponder {
        name: &'static str,
    }
    impl Respond for TokenScopedRootResponder {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let parent = request
                .url
                .query_pairs()
                .find(|(k, _)| k == "parentFileId")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            let list = if parent == "0" {
                vec![serde_json::json!({
                    "fileId": 100,
                    "filename": self.name,
                    "type": 1,
                    "size": 0,
                    "etag": format!("root-{}", self.name),
                    "parentFileId": 0,
                    "trashed": 0
                })]
            } else {
                Vec::new()
            };
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "code": 0,
                "message": "ok",
                "data": { "lastFileId": -1, "fileList": list }
            }))
        }
    }

    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param_is_missing("searchData"))
        .and(header("Authorization", "Bearer token-a"))
        .respond_with(TokenScopedRootResponder { name: "folder-a" })
        .mount(&open_api)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v2/file/list"))
        .and(query_param_is_missing("searchData"))
        .and(header("Authorization", "Bearer token-b"))
        .respond_with(TokenScopedRootResponder { name: "folder-b" })
        .mount(&open_api)
        .await;

    let (client, console_base, trigger_tx, server_task) = start_server_and_wait_ready(
        &data_dir,
        bigbrother::EndpointOverrides {
            pan123_base_url: Some(open_api.uri()),
            ..Default::default()
        },
        console_port,
    )
    .await;

    // 1. Both drives initially unauthorized with no token files
    let status_a0: serde_json::Value = client
        .get(format!("{console_base}/api/drives/pan123-a/auth"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let status_b0: serde_json::Value = client
        .get(format!("{console_base}/api/drives/pan123-b/auth"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status_a0["status"], "unauthorized");
    assert_eq!(status_b0["status"], "unauthorized");
    assert!(!token_a.exists());
    assert!(!token_b.exists());

    // 2. Authorize pan123-a -> only token_a is created; pan123-b stays unauthorized
    let test_a = client
        .post(format!("{console_base}/api/drives/pan123-a/auth/test"))
        .send()
        .await
        .unwrap();
    assert_eq!(test_a.status(), reqwest::StatusCode::OK);
    let test_a_json: serde_json::Value = test_a.json().await.unwrap();
    assert_eq!(test_a_json["status"], "authorized");
    assert!(token_a.exists());
    assert!(fs::read_to_string(&token_a).unwrap().contains("token-a"));
    assert!(!token_b.exists());

    let status_b1: serde_json::Value = client
        .get(format!("{console_base}/api/drives/pan123-b/auth"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status_b1["status"], "unauthorized");

    // 3. Authorize pan123-b -> token_b is created separately without overwriting token_a
    let test_b = client
        .post(format!("{console_base}/api/drives/pan123-b/auth/test"))
        .send()
        .await
        .unwrap();
    assert_eq!(test_b.status(), reqwest::StatusCode::OK);
    let test_b_json: serde_json::Value = test_b.json().await.unwrap();
    assert_eq!(test_b_json["status"], "authorized");
    assert!(fs::read_to_string(&token_a).unwrap().contains("token-a"));
    assert!(fs::read_to_string(&token_b).unwrap().contains("token-b"));

    // 4. Changing pan123-a username invalidates ONLY pan123-a; pan123-b keeps token & auth state
    let update_a = client
        .put(format!("{console_base}/api/drives/pan123-a"))
        .json(&serde_json::json!({
            "name": "Pan123 Account A2",
            "provider": "pan123",
            "enabled": true,
            "priority": 10,
            "remote_path": "/lib-a",
            "username": "alice-v2",
            "password": { "action": "keep" },
            "auth_server_base_url": auth_a.uri()
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(update_a.status(), reqwest::StatusCode::OK);
    assert!(!token_a.exists(), "pan123-a token cache should be removed");
    assert!(
        fs::read_to_string(&token_b).unwrap().contains("token-b"),
        "pan123-b token cache must remain intact"
    );

    let status_a2: serde_json::Value = client
        .get(format!("{console_base}/api/drives/pan123-a/auth"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let status_b2: serde_json::Value = client
        .get(format!("{console_base}/api/drives/pan123-b/auth"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status_a2["status"], "unauthorized");
    assert_eq!(status_b2["status"], "authorized");

    // 5. CRUD + reorder + provider auth capability mapping (Pan115 -> 200, Quark -> 400, missing -> 404)
    let create_115 = client
        .post(format!("{console_base}/api/drives"))
        .json(&serde_json::json!({
            "id": "pan115-extra",
            "name": "115 Extra",
            "provider": "pan115",
            "enabled": true,
            "priority": 30,
            "remote_path": "/115-lib",
            "client_id": "cid-115",
            "refresh_token": { "action": "set", "value": "rt-115" }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_115.status(), reqwest::StatusCode::CREATED);

    let create_quark = client
        .post(format!("{console_base}/api/drives"))
        .json(&serde_json::json!({
            "id": "quark-extra",
            "name": "Quark Extra",
            "provider": "quark",
            "enabled": true,
            "priority": 25,
            "remote_path": "/quark-lib",
            "cookie": { "action": "set", "value": "qk=cookie" }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_quark.status(), reqwest::StatusCode::CREATED);

    let reorder = client
        .put(format!("{console_base}/api/drives/reorder"))
        .json(&serde_json::json!({
            "drive_ids": ["pan123-b", "pan115-extra", "quark-extra", "pan123-a"]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(reorder.status(), reqwest::StatusCode::OK);
    let reorder_json: serde_json::Value = reorder.json().await.unwrap();
    let ordered_ids: Vec<&str> = reorder_json["sections"]["drives"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ordered_ids,
        vec!["pan123-b", "pan115-extra", "quark-extra", "pan123-a"]
    );

    let pan115_status = client
        .get(format!("{console_base}/api/drives/pan115-extra/auth"))
        .send()
        .await
        .unwrap();
    assert_eq!(pan115_status.status(), reqwest::StatusCode::OK);

    let quark_auth = client
        .post(format!("{console_base}/api/drives/quark-extra/auth/test"))
        .send()
        .await
        .unwrap();
    assert_eq!(quark_auth.status(), reqwest::StatusCode::BAD_REQUEST);

    let missing_auth = client
        .get(format!("{console_base}/api/drives/does-not-exist/auth"))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_auth.status(), reqwest::StatusCode::NOT_FOUND);

    // 6. Deleting pan123-b detaches/removes its token cache and yields 404 on auth
    let delete_b = client
        .delete(format!("{console_base}/api/drives/pan123-b"))
        .send()
        .await
        .unwrap();
    assert_eq!(delete_b.status(), reqwest::StatusCode::OK);
    assert!(!token_b.exists());

    let after_delete_b = client
        .get(format!("{console_base}/api/drives/pan123-b/auth"))
        .send()
        .await
        .unwrap();
    assert_eq!(after_delete_b.status(), reqwest::StatusCode::NOT_FOUND);

    auth_a.verify().await;
    auth_b.verify().await;
    shutdown_test_server(trigger_tx, server_task).await;
}
