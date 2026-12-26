use std::{
    fs,
    path::{Path, PathBuf},
    str::FromStr,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use axum::{Router, body::to_bytes, http::StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;

use bigbrother_config::{config::Manager as ConfigManager, coordinator::ConfigCoordinator};

use super::{ConfigState, router};

static TEMP_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDataDir {
    path: PathBuf,
}

impl TempDataDir {
    fn new(with_config_dir: bool) -> Self {
        let counter = TEMP_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "bigbrother-http-config-{}-{counter}",
            std::process::id()
        ));
        if with_config_dir {
            fs::create_dir_all(path.join("config")).unwrap();
        } else {
            fs::create_dir_all(&path).unwrap();
        }
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn config_file(&self) -> PathBuf {
        self.path.join("config/config.yaml")
    }

    fn write_config(&self, yaml: &str) {
        fs::create_dir_all(self.path.join("config")).unwrap();
        fs::write(self.config_file(), yaml).unwrap();
    }
}

impl Drop for TempDataDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

async fn router_for_dir(dir: &TempDataDir) -> Router {
    let manager = ConfigManager::from_str(dir.path().to_str().unwrap()).unwrap();
    let coordinator =
        ConfigCoordinator::new(manager.config_file_path(), manager.app_config().clone());
    router(ConfigState {
        config_coordinator: Some(Arc::new(coordinator)),
    })
}

fn req(method: &str, uri: &str) -> axum::http::Request<axum::body::Body> {
    axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .body(axum::body::Body::empty())
        .unwrap()
}

fn json_req(method: &str, uri: &str, body: Value) -> axum::http::Request<axum::body::Body> {
    axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(axum::body::Body::from(body.to_string()))
        .unwrap()
}

async fn body_text(response: axum::http::Response<axum::body::Body>) -> String {
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[tokio::test]
async fn config_endpoints_return_503_when_coordinator_is_absent() {
    let router = router(ConfigState::default());

    for (method, uri, body) in [
        ("GET", "/api/config", None),
        ("PUT", "/api/config/metadata", Some(json!({}))),
        ("GET", "/api/drives", None),
        ("POST", "/api/drives", Some(json!({}))),
        ("PUT", "/api/drives/d1", Some(json!({}))),
        ("DELETE", "/api/drives/d1", None),
        ("PUT", "/api/drives/reorder", Some(json!({}))),
        ("GET", "/api/sources/sites", None),
        ("POST", "/api/sources/sites", Some(json!({}))),
        ("PUT", "/api/sources/sites/s1", Some(json!({}))),
        ("DELETE", "/api/sources/sites/s1", None),
        ("GET", "/api/notifications", None),
        ("POST", "/api/notifications", Some(json!({}))),
        ("PUT", "/api/notifications/n1", Some(json!({}))),
        ("DELETE", "/api/notifications/n1", None),
    ] {
        let request = match body {
            Some(payload) => json_req(method, uri, payload),
            None => req(method, uri),
        };
        let resp = router.clone().oneshot(request).await.unwrap();
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body_text(resp).await, "config service not available");
    }
}

#[tokio::test]
async fn get_config_masks_all_secrets_across_blocks_and_marks_console_readonly() {
    let dir = TempDataDir::new(true);
    dir.write_config(
        r#"
drives:
  - id: "pan123-main"
    name: "主 123"
    provider: pan123
    enabled: true
    priority: 200
    remote_path: "/Media"
    username: "13800138000"
    password: "Pan123SuperSecretPassword!"
    auth_server_base_url: "https://api.oplist.org"
  - id: "pan115-main"
    name: "115 主盘"
    provider: pan115
    enabled: false
    priority: 100
    remote_path: "/Media115"
    client_id: "115-client-id"
    refresh_token: "rt_115_secret_token_9876"
    cookie: "UID=1_A1; CID=2_C2; SEID=3_S3_9876"
  - id: "quark-main"
    name: "夸克主盘"
    provider: quark
    enabled: true
    priority: 50
    remote_path: "/Quark"
    cookie: "quark_cookie_secret_abcd"
sources:
  telegram:
    enabled: true
    bot_token: "123456:AAH_very_secret_bot_token"
    user_id: 987654
  sites:
    - id: "pan1-main"
      name: "123 社区"
      provider: pan1
      enabled: true
      base_url: "https://123panfx.com"
      cookie: "bbs_sid=abcdef1234567890"
      reply_message: "感谢"
  parsers:
    pan115:
      request_interval_ms: 1500
notifications:
  - id: "tg-main"
    name: "Telegram 通知"
    provider: telegram
    enabled: true
    use_source_bot: false
    bot_token: "654321:AAH_notify_secret_token"
    chat_id: -1001234567890
metadata:
  tmdb:
    api_key: "tmdb_1234567890_secret"
  llm:
    api_key: "sk-proj-secret-abcdef1234"
    base_url: "https://api.openai.com/v1"
    model: "gpt-4o-mini"
media:
  local_path: "/data/strm"
  emby:
    server_url: "http://127.0.0.1:8096"
    api_key: "emby-key-abcd"
    notify:
      enable: true
    proxy:
      enable: true
"#,
    );

    let router = router_for_dir(&dir).await;
    let response = router.oneshot(req("GET", "/api/config")).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let raw = body_text(response).await;

    for secret in [
        "Pan123SuperSecretPassword!",
        "rt_115_secret_token_9876",
        "UID=1_A1; CID=2_C2; SEID=3_S3_9876",
        "quark_cookie_secret_abcd",
        "bbs_sid=abcdef1234567890",
        "tmdb_1234567890_secret",
        "sk-proj-secret-abcdef1234",
        "123456:AAH_very_secret_bot_token",
        "654321:AAH_notify_secret_token",
        "emby-key-abcd",
    ] {
        assert!(
            !raw.contains(secret),
            "GET /api/config leaked secret `{secret}` in body: {raw}"
        );
    }

    let json: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(json["readonly_sections"], json!(["console"]));
    assert_eq!(json["pending_restart_sections"], json!([]));
    assert_eq!(json["sections"]["console"]["readonly"], true);

    assert_eq!(
        json["sections"]["sources"]["telegram"]["bot_token"]["preview"],
        "1234...oken"
    );
    assert_eq!(
        json["sections"]["sources"]["sites"][0]["cookie"]["preview"],
        "bbs_...7890"
    );
    assert_eq!(
        json["sections"]["notifications"][0]["bot_token"]["preview"],
        "6543...oken"
    );
    assert_eq!(
        json["sections"]["metadata"]["tmdb"]["api_key"]["preview"],
        "tmdb...cret"
    );
    assert_eq!(
        json["sections"]["metadata"]["llm"]["api_key"]["preview"],
        "sk-p...1234"
    );
    assert_eq!(
        json["sections"]["media"]["emby"]["api_key"]["preview"],
        "emby...abcd"
    );
}

#[tokio::test]
async fn secret_tristate_keep_set_clear_and_reject_empty_set_for_drives_and_metadata() {
    let dir = TempDataDir::new(true);
    dir.write_config(
        r#"
drives:
  - id: "d1"
    name: "D1"
    provider: pan123
    enabled: true
    priority: 100
    remote_path: "/Media"
    username: "alice"
    password: "initial-password"
    auth_server_base_url: "https://api.oplist.org"
metadata:
  tmdb:
    api_key: "tmdb_initial_secret_key"
  llm:
    api_key: "sk-initial-key"
    base_url: "https://api.openai.com/v1"
    model: "gpt-4o-mini"
"#,
    );
    let router = router_for_dir(&dir).await;

    // Omitting password -> Keep, while changing username via PUT /api/drives/d1
    let resp = router
        .clone()
        .oneshot(json_req(
            "PUT",
            "/api/drives/d1",
            json!({
                "name": "D1 Updated",
                "provider": "pan123",
                "enabled": true,
                "remote_path": "/Media",
                "username": "bob",
                "auth_server_base_url": "https://api.oplist.org/"
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let manager = ConfigManager::from_str(dir.path().to_str().unwrap()).unwrap();
    assert_eq!(
        manager.get_drives()[0].pan123().unwrap().password,
        "initial-password"
    );

    // Explicit Keep on metadata.tmdb.api_key + Set on metadata.llm.api_key
    let resp = router
        .clone()
        .oneshot(json_req(
            "PUT",
            "/api/config/metadata",
            json!({
                "tmdb": { "api_key": { "action": "keep" } },
                "llm": {
                    "api_key": { "action": "set", "value": "sk-updated-9999" },
                    "base_url": "https://llm.example.com/v1/",
                    "model": "qwen-plus"
                }
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = serde_json::from_str(&body_text(resp).await).unwrap();
    assert_eq!(
        body["sections"]["metadata"]["tmdb"]["api_key"],
        json!({ "configured": true, "preview": "tmdb..._key" })
    );
    assert_eq!(
        body["sections"]["metadata"]["llm"]["api_key"],
        json!({ "configured": true, "preview": "sk-u...9999" })
    );

    // Empty Set -> 400 and disk unchanged
    let before = fs::read_to_string(dir.config_file()).unwrap();
    let resp = router
        .clone()
        .oneshot(json_req(
            "PUT",
            "/api/config/metadata",
            json!({
                "tmdb": { "api_key": { "action": "set", "value": "   " } },
                "llm": { "api_key": { "action": "keep" }, "base_url": "", "model": "" }
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    assert_eq!(fs::read_to_string(dir.config_file()).unwrap(), before);

    // Explicit Clear -> removes tmdb api_key
    let resp = router
        .clone()
        .oneshot(json_req(
            "PUT",
            "/api/config/metadata",
            json!({
                "tmdb": { "api_key": { "action": "clear" } },
                "llm": { "api_key": { "action": "keep" }, "base_url": "", "model": "" }
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let manager = ConfigManager::from_str(dir.path().to_str().unwrap()).unwrap();
    assert!(manager.get_tmdb_config().api_key.is_empty());
    assert_eq!(manager.get_llm_config().api_key, "sk-updated-9999");
}

#[tokio::test]
async fn drives_source_sites_and_notifications_crud_endpoints_work() {
    let dir = TempDataDir::new(true);
    dir.write_config("");
    let router = router_for_dir(&dir).await;

    // POST /api/sources/sites
    let resp = router
        .clone()
        .oneshot(json_req(
            "POST",
            "/api/sources/sites",
            json!({
                "id": "pan1-main",
                "name": "主社区",
                "provider": "pan1",
                "enabled": true,
                "base_url": "https://123panfx.com/",
                "cookie": { "action": "set", "value": "sid=abc123456" },
                "reply_message": "感谢分享"
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let body: Value = serde_json::from_str(&body_text(resp).await).unwrap();
    assert_eq!(
        body["sections"]["sources"]["sites"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // Duplicate site ID -> 400
    let dup = router
        .clone()
        .oneshot(json_req(
            "POST",
            "/api/sources/sites",
            json!({ "id": "pan1-main", "provider": "pan1" }),
        ))
        .await
        .unwrap();
    assert_eq!(dup.status(), StatusCode::BAD_REQUEST);

    // PUT /api/sources/sites/pan1-main keeps cookie when omitted
    let upd = router
        .clone()
        .oneshot(json_req(
            "PUT",
            "/api/sources/sites/pan1-main",
            json!({
                "name": "主社区已更新",
                "provider": "pan1",
                "enabled": false,
                "base_url": "https://forum.example.com",
                "reply_message": "谢谢"
            }),
        ))
        .await
        .unwrap();
    assert_eq!(upd.status(), StatusCode::OK);
    let list_sites = router
        .clone()
        .oneshot(req("GET", "/api/sources/sites"))
        .await
        .unwrap();
    assert_eq!(list_sites.status(), StatusCode::OK);
    let list_sites_body: Value = serde_json::from_str(&body_text(list_sites).await).unwrap();
    assert_eq!(list_sites_body["sites"][0]["name"], "主社区已更新");
    assert_eq!(list_sites_body["sites"][0]["cookie"]["configured"], true);

    // DELETE /api/sources/sites/pan1-main
    let del_site = router
        .clone()
        .oneshot(req("DELETE", "/api/sources/sites/pan1-main"))
        .await
        .unwrap();
    assert_eq!(del_site.status(), StatusCode::OK);
    let del_site_body: Value = serde_json::from_str(&body_text(del_site).await).unwrap();
    assert!(
        del_site_body["sections"]["sources"]["sites"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    // POST /api/notifications
    let notif_create = router
        .clone()
        .oneshot(json_req(
            "POST",
            "/api/notifications",
            json!({
                "id": "tg-group",
                "name": "群通知",
                "provider": "telegram",
                "enabled": true,
                "use_source_bot": false,
                "bot_token": { "action": "set", "value": "999:token_abcdef" },
                "chat_id": -100123456,
                "api_url": "http://127.0.0.1:8081"
            }),
        ))
        .await
        .unwrap();
    assert_eq!(notif_create.status(), StatusCode::CREATED);

    // PUT /api/notifications/tg-group switches to use_source_bot and clears api_url
    let notif_upd = router
        .clone()
        .oneshot(json_req(
            "PUT",
            "/api/notifications/tg-group",
            json!({
                "name": "复用来源通知",
                "provider": "telegram",
                "enabled": true,
                "use_source_bot": true,
                "chat_id": 0,
                "api_url": null
            }),
        ))
        .await
        .unwrap();
    assert_eq!(notif_upd.status(), StatusCode::OK);
    let notif_upd_body: Value = serde_json::from_str(&body_text(notif_upd).await).unwrap();
    assert_eq!(
        notif_upd_body["sections"]["notifications"][0]["api_url"],
        Value::Null
    );
    assert_eq!(
        notif_upd_body["sections"]["notifications"][0]["use_source_bot"],
        true
    );

    // DELETE /api/notifications/tg-group
    let notif_del = router
        .clone()
        .oneshot(req("DELETE", "/api/notifications/tg-group"))
        .await
        .unwrap();
    assert_eq!(notif_del.status(), StatusCode::OK);
}

#[tokio::test]
async fn validation_failures_return_400_details_and_do_not_mutate_disk_or_state() {
    let dir = TempDataDir::new(true);
    let initial_yaml = r#"sources:
  parsers:
    pan115:
      request_interval_ms: 1500
"#;
    dir.write_config(initial_yaml);
    let router = router_for_dir(&dir).await;

    let invalid_cases = vec![
        (
            "/api/drives",
            "POST",
            json!({ "id": "reorder", "provider": "pan123", "remote_path": "/a" }),
            "id",
        ),
        (
            "/api/config/sources.parsers",
            "PUT",
            json!({ "pan115": { "request_interval_ms": -5 } }),
            "pan115.request_interval_ms",
        ),
        (
            "/api/config/sources.parsers",
            "PUT",
            json!({ "pan115": { "request_interval_ms": 99_999 } }),
            "pan115.request_interval_ms",
        ),
        (
            "/api/sources/sites",
            "POST",
            json!({ "id": "pan1-a", "provider": "pan1", "base_url": "not-a-url" }),
            "base_url",
        ),
        (
            "/api/notifications",
            "POST",
            json!({
                "id": "tg-a",
                "provider": "telegram",
                "enabled": true,
                "use_source_bot": false,
                "chat_id": 0
            }),
            "bot_token",
        ),
        (
            "/api/config/metadata",
            "PUT",
            json!({
                "tmdb": { "api_key": { "action": "keep" } },
                "llm": { "api_key": { "action": "keep" }, "base_url": "ws://openai.local/v1", "model": "gpt-4o" }
            }),
            "llm.base_url",
        ),
        (
            "/api/config/sources.telegram",
            "PUT",
            json!({ "enabled": true, "user_id": 100 }),
            "bot_token",
        ),
        (
            "/api/config/sources.telegram",
            "PUT",
            json!({ "enabled": false, "user_id": -1, "api_url": "http://127.0.0.1:8081" }),
            "user_id",
        ),
        (
            "/api/config/media.emby",
            "PUT",
            json!({
                "server_url": "",
                "api_key": { "action": "keep" },
                "notify": { "enable": true, "path_mapping": { "local_prefix": "", "emby_prefix": "" } },
                "proxy": { "enable": false, "host": "0.0.0.0", "port": 8097 }
            }),
            "server_url",
        ),
        (
            "/api/config/media.emby",
            "PUT",
            json!({
                "server_url": "",
                "api_key": { "action": "keep" },
                "notify": { "enable": false },
                "proxy": { "enable": true, "host": "0.0.0.0", "port": 0 }
            }),
            "proxy.port",
        ),
        (
            "/api/config/media.server",
            "PUT",
            json!({
                "host": "bad host",
                "port": 70000,
                "advertise_base_url": "ftp://media",
                "strm_path_prefix": "d"
            }),
            "strm_path_prefix",
        ),
    ];

    for (uri, method, payload, expected_field) in invalid_cases {
        let resp = router
            .clone()
            .oneshot(json_req(method, uri, payload))
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::BAD_REQUEST,
            "expected 400 for {method} {uri}"
        );
        let body: Value = serde_json::from_str(&body_text(resp).await).unwrap();
        let errors = body["errors"].as_array().unwrap();
        assert!(
            errors.iter().any(|e| e["field"] == expected_field),
            "expected field `{expected_field}` in errors: {body}"
        );
        assert_eq!(fs::read_to_string(dir.config_file()).unwrap(), initial_yaml);
    }
}

#[tokio::test]
async fn console_is_readonly_and_legacy_sections_return_400() {
    let dir = TempDataDir::new(true);
    let initial = "sources:\n  parsers:\n    pan115:\n      request_interval_ms: 1500\n";
    dir.write_config(initial);
    let router = router_for_dir(&dir).await;

    let console_resp = router
        .clone()
        .oneshot(json_req(
            "PUT",
            "/api/config/console",
            json!({ "enable": false, "host": "127.0.0.1", "port": 3201 }),
        ))
        .await
        .unwrap();
    assert_eq!(console_resp.status(), StatusCode::FORBIDDEN);
    assert_eq!(fs::read_to_string(dir.config_file()).unwrap(), initial);

    for legacy in ["pan189", "pan123", "pan115", "openai", "emby_proxy"] {
        let resp = router
            .clone()
            .oneshot(json_req("PUT", &format!("/api/config/{legacy}"), json!({})))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        assert_eq!(fs::read_to_string(dir.config_file()).unwrap(), initial);
    }
}

#[tokio::test]
async fn pending_restart_sections_tracks_media_server_and_emby_proxy_listener_only() {
    let dir = TempDataDir::new(true);
    dir.write_config("");
    let router = router_for_dir(&dir).await;

    // Hot-reloadable Emby credentials/notify change should NOT mark pending restart
    let resp = router
        .clone()
        .oneshot(json_req(
            "PUT",
            "/api/config/media.emby",
            json!({
                "server_url": "http://127.0.0.1:8096",
                "api_key": { "action": "set", "value": "emby-secret" },
                "notify": { "enable": true, "path_mapping": { "local_prefix": "/a", "emby_prefix": "/b" } },
                "proxy": { "enable": false, "host": "0.0.0.0", "port": 8097 }
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = serde_json::from_str(&body_text(resp).await).unwrap();
    assert_eq!(body["pending_restart_sections"], json!([]));

    // media.server change triggers restart
    let resp = router
        .clone()
        .oneshot(json_req(
            "PUT",
            "/api/config/media.server",
            json!({
                "host": "0.0.0.0",
                "port": 3100,
                "advertise_base_url": "https://media.example.com",
                "strm_path_prefix": "/d"
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = serde_json::from_str(&body_text(resp).await).unwrap();
    assert_eq!(body["pending_restart_sections"], json!(["media.server"]));

    // Enabling proxy listener triggers media.emby.proxy restart
    let resp = router
        .clone()
        .oneshot(json_req(
            "PUT",
            "/api/config/media.emby",
            json!({
                "server_url": "http://127.0.0.1:8096",
                "api_key": { "action": "keep" },
                "notify": { "enable": true, "path_mapping": { "local_prefix": "/a", "emby_prefix": "/b" } },
                "proxy": { "enable": true, "host": "0.0.0.0", "port": 8097 }
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = serde_json::from_str(&body_text(resp).await).unwrap();
    assert_eq!(
        body["pending_restart_sections"],
        json!(["media.server", "media.emby.proxy"])
    );
}

#[tokio::test]
async fn concurrent_section_updates_create_config_dir_and_preserve_all_writes() {
    let dir = TempDataDir::new(false);
    assert!(!dir.path().join("config").exists());
    let router = router_for_dir(&dir).await;

    let (r1, r2, r3, r4) = tokio::join!(
        router.clone().oneshot(json_req(
            "PUT",
            "/api/config/sources.parsers",
            json!({ "pan115": { "request_interval_ms": 2200 } })
        )),
        router.clone().oneshot(json_req(
            "PUT",
            "/api/config/media.local",
            json!({ "local_path": "/l1" })
        )),
        router.clone().oneshot(json_req(
            "PUT",
            "/api/config/metadata",
            json!({
                "tmdb": { "api_key": { "action": "set", "value": "tmdb_concurrent_key" } },
                "llm": {
                    "api_key": { "action": "set", "value": "sk-concurrent-key" },
                    "base_url": "https://api.openai.com/v1",
                    "model": "gpt-4o-mini"
                }
            })
        )),
        router.clone().oneshot(json_req(
            "PUT",
            "/api/config/sources.telegram",
            json!({
                "enabled": true,
                "bot_token": { "action": "set", "value": "111:bot_token" },
                "user_id": 42
            })
        )),
    );

    assert_eq!(r1.unwrap().status(), StatusCode::OK);
    assert_eq!(r2.unwrap().status(), StatusCode::OK);
    assert_eq!(r3.unwrap().status(), StatusCode::OK);
    assert_eq!(r4.unwrap().status(), StatusCode::OK);

    let manager = ConfigManager::from_str(dir.path().to_str().unwrap()).unwrap();
    assert_eq!(
        manager.get_pan115_parser_config().get_request_interval_ms(),
        2200
    );
    assert_eq!(manager.get_media_config().local_path, "/l1");
    assert_eq!(manager.get_tmdb_config().api_key, "tmdb_concurrent_key");
    assert_eq!(manager.get_llm_config().api_key, "sk-concurrent-key");
    assert!(manager.get_telegram_source_config().enabled);
    assert_eq!(manager.get_telegram_source_config().user_id, 42);
}

#[tokio::test]
async fn ntfy_notifications_crud_redacts_secrets_and_validates_fields() {
    let dir = TempDataDir::new(true);
    let initial_yaml = "notifications: []\n";
    dir.write_config(initial_yaml);
    let router = router_for_dir(&dir).await;

    // POST valid ntfy channel with Bearer token
    let create_resp = router
        .clone()
        .oneshot(json_req(
            "POST",
            "/api/notifications",
            json!({
                "id": "ntfy-main",
                "name": "主 ntfy",
                "provider": "ntfy",
                "enabled": true,
                "server_url": "",
                "topic": "media-alerts",
                "token": { "action": "set", "value": "tk_http_secret_1234" },
                "title": "",
                "priority": 4,
                "tags": [" movie ", "", "alert"]
            }),
        ))
        .await
        .unwrap();
    assert_eq!(create_resp.status(), StatusCode::CREATED);
    let create_text = body_text(create_resp).await;
    assert!(!create_text.contains("tk_http_secret_1234"));
    let create_json: Value = serde_json::from_str(&create_text).unwrap();
    assert_eq!(create_json["pending_restart_sections"], json!([]));
    let ch = &create_json["sections"]["notifications"][0];
    assert_eq!(ch["provider"], "ntfy");
    assert_eq!(ch["server_url"], "https://ntfy.sh");
    assert_eq!(ch["title"], "BigBrother");
    assert_eq!(ch["priority"], 4);
    assert_eq!(ch["tags"], json!(["movie", "alert"]));
    assert_eq!(ch["token"]["configured"], true);
    assert!(ch["token"]["preview"].is_string());
    assert_eq!(ch["password"]["configured"], false);
    assert!(ch["password"]["preview"].is_null());

    // GET /api/notifications & /api/config redact token and password
    let list_resp = router
        .clone()
        .oneshot(req("GET", "/api/notifications"))
        .await
        .unwrap();
    assert_eq!(list_resp.status(), StatusCode::OK);
    let list_text = body_text(list_resp).await;
    assert!(!list_text.contains("tk_http_secret_1234"));

    // Validation failures return 400 with field names and do not mutate disk
    let saved_yaml = fs::read_to_string(dir.config_file()).unwrap();
    let invalid_cases = vec![
        (
            "POST",
            "/api/notifications",
            json!({ "id": "bad-url", "provider": "ntfy", "topic": "ok", "server_url": "ftp://x" }),
            "server_url",
        ),
        (
            "POST",
            "/api/notifications",
            json!({ "id": "no-topic", "provider": "ntfy", "enabled": true, "topic": "   " }),
            "topic",
        ),
        (
            "POST",
            "/api/notifications",
            json!({ "id": "bad-topic", "provider": "ntfy", "enabled": false, "topic": "a/b" }),
            "topic",
        ),
        (
            "POST",
            "/api/notifications",
            json!({ "id": "bad-prio", "provider": "ntfy", "topic": "ok", "priority": 6 }),
            "priority",
        ),
        (
            "POST",
            "/api/notifications",
            json!({
                "id": "conflict-auth",
                "provider": "ntfy",
                "topic": "ok",
                "token": { "action": "set", "value": "tk_1" },
                "username": "alice",
                "password": { "action": "set", "value": "pw" }
            }),
            "token",
        ),
        (
            "POST",
            "/api/notifications",
            json!({
                "id": "basic-only-user",
                "provider": "ntfy",
                "topic": "ok",
                "username": "alice"
            }),
            "password",
        ),
        (
            "POST",
            "/api/notifications",
            json!({
                "id": "basic-only-pw",
                "provider": "ntfy",
                "topic": "ok",
                "password": { "action": "set", "value": "pw" }
            }),
            "username",
        ),
    ];

    for (method, uri, payload, expected_field) in invalid_cases {
        let resp = router
            .clone()
            .oneshot(json_req(method, uri, payload))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{method} {uri}");
        let body: Value = serde_json::from_str(&body_text(resp).await).unwrap();
        assert!(
            body["errors"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["field"] == expected_field),
            "expected field `{expected_field}` in {body}"
        );
        assert_eq!(fs::read_to_string(dir.config_file()).unwrap(), saved_yaml);
    }

    // PUT switches auth to Basic Auth and keeps password preview null
    let upd_resp = router
        .clone()
        .oneshot(json_req(
            "PUT",
            "/api/notifications/ntfy-main",
            json!({
                "name": "主 ntfy Basic",
                "provider": "ntfy",
                "enabled": true,
                "server_url": "https://ntfy.example.com/app/",
                "topic": "media-ops",
                "token": { "action": "clear" },
                "username": "ops",
                "password": { "action": "set", "value": "pw-super-secret" },
                "priority": 2
            }),
        ))
        .await
        .unwrap();
    assert_eq!(upd_resp.status(), StatusCode::OK);
    let upd_text = body_text(upd_resp).await;
    assert!(!upd_text.contains("pw-super-secret"));
    let upd_json: Value = serde_json::from_str(&upd_text).unwrap();
    let ch = &upd_json["sections"]["notifications"][0];
    assert_eq!(ch["token"]["configured"], false);
    assert_eq!(ch["password"]["configured"], true);
    assert!(ch["password"]["preview"].is_null());
    assert_eq!(ch["server_url"], "https://ntfy.example.com/app");

    // DELETE removes the channel
    let del_resp = router
        .clone()
        .oneshot(req("DELETE", "/api/notifications/ntfy-main"))
        .await
        .unwrap();
    assert_eq!(del_resp.status(), StatusCode::OK);
    let del_json: Value = serde_json::from_str(&body_text(del_resp).await).unwrap();
    assert!(
        del_json["sections"]["notifications"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn media_emby_webhook_config_roundtrip_masks_token_and_never_marks_restart() {
    let dir = TempDataDir::new(true);
    dir.write_config("");
    let router = router_for_dir(&dir).await;

    let resp = router
        .clone()
        .oneshot(json_req(
            "PUT",
            "/api/config/media.emby",
            json!({
                "server_url": "",
                "api_key": { "action": "keep" },
                "notify": { "enable": false },
                "proxy": { "enable": false, "host": "0.0.0.0", "port": 8097 },
                "webhook": {
                    "enable": true,
                    "token": { "action": "set", "value": "wh-plain-secret-0001" }
                }
            }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body_raw = body_text(resp).await;
    assert!(!body_raw.contains("wh-plain-secret-0001"));
    let body: Value = serde_json::from_str(&body_raw).unwrap();
    assert_eq!(body["pending_restart_sections"], json!([]));
    assert_eq!(
        body["sections"]["media"]["emby"]["webhook"],
        json!({
            "enable": true,
            "token": { "configured": true, "preview": "wh-p...0001" }
        })
    );

    let get_resp = router
        .clone()
        .oneshot(req("GET", "/api/config"))
        .await
        .unwrap();
    assert_eq!(get_resp.status(), StatusCode::OK);
    let get_raw = body_text(get_resp).await;
    assert!(!get_raw.contains("wh-plain-secret-0001"));

    let bad_resp = router
        .clone()
        .oneshot(json_req(
            "PUT",
            "/api/config/media.emby",
            json!({
                "server_url": "",
                "api_key": { "action": "keep" },
                "notify": { "enable": false },
                "proxy": { "enable": false, "host": "0.0.0.0", "port": 8097 },
                "webhook": {
                    "enable": true,
                    "token": { "action": "set", "value": "   " }
                }
            }),
        ))
        .await
        .unwrap();
    assert_eq!(bad_resp.status(), StatusCode::BAD_REQUEST);
    let bad_body: Value = serde_json::from_str(&body_text(bad_resp).await).unwrap();
    assert!(
        bad_body["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["field"] == "webhook.token")
    );
}
