use axum::{
    extract::{Path, State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Serialize;

use crate::interface::config_coordinator::{ConfigUpdateError, FieldValidationError};

use super::console::{ConsoleContext, app_error_to_response, json_response};

#[derive(Debug, Serialize)]
struct ConfigErrorResponse {
    error: String,
    errors: Vec<FieldValidationError>,
}

pub(super) async fn get_config(State(ctx): State<ConsoleContext>) -> Response {
    let Some(coordinator) = ctx.config_coordinator.as_ref() else {
        return unavailable();
    };
    match coordinator.read_view() {
        Ok(view) => json_response(StatusCode::OK, &view),
        Err(err) => app_error_to_response(err),
    }
}

pub(super) async fn update_config_section(
    State(ctx): State<ConsoleContext>,
    Path(section): Path<String>,
    body: Result<axum::Json<serde_json::Value>, JsonRejection>,
) -> Response {
    let Some(coordinator) = ctx.config_coordinator.as_ref() else {
        return unavailable();
    };

    let axum::Json(payload) = match body {
        Ok(json) => json,
        Err(rejection) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &ConfigErrorResponse {
                    error: format!("invalid JSON payload: {rejection}"),
                    errors: Vec::new(),
                },
            );
        }
    };

    match coordinator.update_section(&section, payload).await {
        Ok(view) => json_response(StatusCode::OK, &view),
        Err(ConfigUpdateError::ReadOnlySection(name)) => json_response(
            StatusCode::FORBIDDEN,
            &ConfigErrorResponse {
                error: format!(
                    "{name} section is read-only; edit config.yaml and restart the server"
                ),
                errors: Vec::new(),
            },
        ),
        Err(ConfigUpdateError::UnknownSection(name)) => json_response(
            StatusCode::BAD_REQUEST,
            &ConfigErrorResponse {
                error: format!("unknown config section: {name}"),
                errors: Vec::new(),
            },
        ),
        Err(ConfigUpdateError::Validation(errors)) => {
            let summary = errors
                .iter()
                .map(|err| format!("{}: {}", err.field, err.message))
                .collect::<Vec<_>>()
                .join("; ");
            json_response(
                StatusCode::BAD_REQUEST,
                &ConfigErrorResponse {
                    error: summary,
                    errors,
                },
            )
        }
        Err(ConfigUpdateError::App(err)) => app_error_to_response(err),
    }
}

fn unavailable() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        "config service not available",
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::{Path, PathBuf},
        sync::atomic::{AtomicU64, Ordering},
    };

    use axum::{Router, body::to_bytes, http::StatusCode};
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use crate::{
        application::file_index::FileIndexService,
        infrastructure::repo::{
            file_index::SeaOrmFileIndexRepository, import_record::SeaOrmImportRecordRepository,
        },
        interface::{
            cli::config::Manager as ConfigManager,
            config_coordinator::ConfigCoordinator,
            http::console::{ConsoleContext, new_router},
        },
        migration::{Migrator, MigratorTrait},
    };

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

    async fn fresh_db() -> sea_orm::DatabaseConnection {
        let mut options = sea_orm::ConnectOptions::new("sqlite::memory:");
        options.sqlx_logging(false);
        let db = sea_orm::Database::connect(options).await.unwrap();
        Migrator::up(&db, None).await.unwrap();
        db
    }

    async fn router_for_dir(dir: &TempDataDir) -> Router {
        let db = fresh_db().await;
        let repo = SeaOrmImportRecordRepository::new(db.clone());
        let files = FileIndexService::new(SeaOrmFileIndexRepository::new(db));
        let manager = ConfigManager::try_from(dir.path().to_str().unwrap()).unwrap();
        let coordinator =
            ConfigCoordinator::new(manager.config_file_path(), manager.app_config().clone());
        new_router(ConsoleContext::new_with_config(repo, files, coordinator))
    }

    fn get_req(uri: &str) -> axum::http::Request<axum::body::Body> {
        axum::http::Request::builder()
            .method("GET")
            .uri(uri)
            .body(axum::body::Body::empty())
            .unwrap()
    }

    fn put_json(uri: &str, body: Value) -> axum::http::Request<axum::body::Body> {
        axum::http::Request::builder()
            .method("PUT")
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
        let db = fresh_db().await;
        let repo = SeaOrmImportRecordRepository::new(db.clone());
        let files = FileIndexService::new(SeaOrmFileIndexRepository::new(db));
        let router = new_router(ConsoleContext::new_without_import(repo, files));

        let get_resp = router
            .clone()
            .oneshot(get_req("/api/config"))
            .await
            .unwrap();
        assert_eq!(get_resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body_text(get_resp).await, "config service not available");

        let put_resp = router
            .oneshot(put_json("/api/config/tmdb", json!({})))
            .await
            .unwrap();
        assert_eq!(put_resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn get_config_masks_all_seven_secrets_and_marks_console_readonly() {
        let dir = TempDataDir::new(true);
        dir.write_config(
            r#"
pan123:
  username: "13800138000"
  password: "Pan123SuperSecretPassword!"
  auth_server_base_url: "https://api.oplist.org"
pan1:
  base_url: "https://123panfx.com"
  cookie: "bbs_sid=abcdef1234567890"
  reply_message: "感谢"
tmdb:
  api_key: "tmdb_1234567890_secret"
openai:
  api_key: "sk-proj-secret-abcdef1234"
  base_url: "https://api.openai.com/v1"
  model: "gpt-4o-mini"
telegram:
  bot_token: "123456:AAH_very_secret_bot_token"
  user_id: 987654
emby:
  enable: true
  server_url: "http://127.0.0.1:8096"
  api_key: "emby-key-abcd"
emby_proxy:
  enable: true
  upstream_base_url: "http://127.0.0.1:8096"
  api_key: "tiny"
"#,
        );

        let router = router_for_dir(&dir).await;
        let response = router.oneshot(get_req("/api/config")).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let raw = body_text(response).await;

        for secret in [
            "Pan123SuperSecretPassword!",
            "bbs_sid=abcdef1234567890",
            "tmdb_1234567890_secret",
            "sk-proj-secret-abcdef1234",
            "123456:AAH_very_secret_bot_token",
            "emby-key-abcd",
            "tiny",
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
        assert_eq!(json["sections"]["pan123"]["username"], "13800138000");
        assert_eq!(
            json["sections"]["pan123"]["password"],
            json!({ "configured": true, "preview": null })
        );
        assert_eq!(json["sections"]["pan1"]["cookie"]["configured"], true);
        assert_eq!(json["sections"]["pan1"]["cookie"]["preview"], "bbs_...7890");
        assert_eq!(
            json["sections"]["tmdb"]["api_key"]["preview"],
            "tmdb...cret"
        );
        assert_eq!(
            json["sections"]["openai"]["api_key"]["preview"],
            "sk-p...1234"
        );
        assert_eq!(
            json["sections"]["telegram"]["bot_token"]["preview"],
            "1234...oken"
        );
        assert_eq!(
            json["sections"]["emby"]["api_key"]["preview"],
            "emby...abcd"
        );
        assert_eq!(json["sections"]["emby_proxy"]["api_key"]["preview"], "****");
    }

    #[tokio::test]
    async fn secret_tristate_keep_set_clear_and_reject_empty_set() {
        let dir = TempDataDir::new(true);
        dir.write_config(
            r#"
pan123:
  username: "alice"
  password: "initial-password"
  auth_server_base_url: "https://api.oplist.org"
tmdb:
  api_key: "tmdb_initial_secret_key"
"#,
        );
        let router = router_for_dir(&dir).await;

        // Omitting password -> Keep, while changing username
        let resp = router
            .clone()
            .oneshot(put_json(
                "/api/config/pan123",
                json!({
                    "username": "bob",
                    "auth_server_base_url": "https://api.oplist.org/"
                }),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body: Value = serde_json::from_str(&body_text(resp).await).unwrap();
        assert_eq!(body["sections"]["pan123"]["username"], "bob");
        assert_eq!(
            body["sections"]["pan123"]["password"],
            json!({ "configured": true, "preview": null })
        );
        let manager = ConfigManager::try_from(dir.path().to_str().unwrap()).unwrap();
        assert_eq!(manager.get_pan123_config().password, "initial-password");
        assert_eq!(
            manager.get_pan123_config().auth_server_base_url,
            "https://api.oplist.org"
        );

        // Explicit Keep on tmdb.api_key
        let resp = router
            .clone()
            .oneshot(put_json(
                "/api/config/tmdb",
                json!({ "api_key": { "action": "keep" } }),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let manager = ConfigManager::try_from(dir.path().to_str().unwrap()).unwrap();
        assert_eq!(manager.get_tmdb_config().api_key, "tmdb_initial_secret_key");

        // Set new value
        let resp = router
            .clone()
            .oneshot(put_json(
                "/api/config/tmdb",
                json!({ "api_key": { "action": "set", "value": "tmdb_updated_9999" } }),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body: Value = serde_json::from_str(&body_text(resp).await).unwrap();
        assert_eq!(
            body["sections"]["tmdb"]["api_key"],
            json!({ "configured": true, "preview": "tmdb...9999" })
        );

        // Empty Set -> 400 and disk unchanged
        let before = fs::read_to_string(dir.config_file()).unwrap();
        let resp = router
            .clone()
            .oneshot(put_json(
                "/api/config/tmdb",
                json!({ "api_key": { "action": "set", "value": "   " } }),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        assert_eq!(fs::read_to_string(dir.config_file()).unwrap(), before);

        // Explicit Clear -> removes value
        let resp = router
            .clone()
            .oneshot(put_json(
                "/api/config/tmdb",
                json!({ "api_key": { "action": "clear" } }),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body: Value = serde_json::from_str(&body_text(resp).await).unwrap();
        assert_eq!(
            body["sections"]["tmdb"]["api_key"],
            json!({ "configured": false, "preview": null })
        );
        let manager = ConfigManager::try_from(dir.path().to_str().unwrap()).unwrap();
        assert!(manager.get_tmdb_config().api_key.is_empty());
    }

    #[tokio::test]
    async fn validation_failures_return_400_details_and_do_not_mutate_disk_or_state() {
        let dir = TempDataDir::new(true);
        let initial_yaml = r#"pan115:
  request_interval_ms: 1500
"#;
        dir.write_config(initial_yaml);
        let router = router_for_dir(&dir).await;

        let invalid_cases = vec![
            (
                "pan123",
                json!({ "username": "u", "auth_server_base_url": "ftp://oplist.org" }),
                "auth_server_base_url",
            ),
            (
                "pan115",
                json!({ "request_interval_ms": -5 }),
                "request_interval_ms",
            ),
            (
                "pan115",
                json!({ "request_interval_ms": 99_999 }),
                "request_interval_ms",
            ),
            (
                "pan1",
                json!({ "base_url": "not-a-url", "reply_message": "hi" }),
                "base_url",
            ),
            (
                "openai",
                json!({ "base_url": "ws://openai.local/v1", "model": "gpt-4o" }),
                "base_url",
            ),
            (
                "telegram",
                json!({ "user_id": -1, "api_url": "http://127.0.0.1:8081" }),
                "user_id",
            ),
            (
                "telegram",
                json!({ "user_id": 100, "api_url": "localhost:8081" }),
                "api_url",
            ),
            (
                "emby",
                json!({
                    "enable": true,
                    "server_url": "",
                    "api_key": { "action": "keep" },
                    "path_mapping": { "local_prefix": "", "emby_prefix": "" }
                }),
                "server_url",
            ),
            (
                "emby_proxy",
                json!({
                    "enable": true,
                    "host": "0.0.0.0",
                    "port": 0,
                    "upstream_base_url": ""
                }),
                "port",
            ),
            (
                "media_server",
                json!({
                    "host": "bad host",
                    "port": 70000,
                    "advertise_base_url": "ftp://media",
                    "strm_path_prefix": "d"
                }),
                "strm_path_prefix",
            ),
        ];

        for (section, payload, expected_field) in invalid_cases {
            let resp = router
                .clone()
                .oneshot(put_json(&format!("/api/config/{section}"), payload))
                .await
                .unwrap();
            assert_eq!(
                resp.status(),
                StatusCode::BAD_REQUEST,
                "expected 400 for {section}"
            );
            let body: Value = serde_json::from_str(&body_text(resp).await).unwrap();
            let errors = body["errors"].as_array().unwrap();
            assert!(
                errors.iter().any(|e| e["field"] == expected_field),
                "expected field `{expected_field}` in errors: {body}"
            );
            assert_eq!(fs::read_to_string(dir.config_file()).unwrap(), initial_yaml);
        }

        // Malformed JSON also returns 400 rather than 422
        let bad_json_req = axum::http::Request::builder()
            .method("PUT")
            .uri("/api/config/pan115")
            .header("content-type", "application/json")
            .body(axum::body::Body::from("{not-json"))
            .unwrap();
        let bad_json_resp = router.clone().oneshot(bad_json_req).await.unwrap();
        assert_eq!(bad_json_resp.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn emby_enable_requires_both_server_url_and_api_key() {
        let dir = TempDataDir::new(true);
        dir.write_config("");
        let router = router_for_dir(&dir).await;

        let resp = router
            .clone()
            .oneshot(put_json(
                "/api/config/emby",
                json!({
                    "enable": true,
                    "server_url": "http://127.0.0.1:8096",
                    "api_key": { "action": "keep" },
                    "path_mapping": { "local_prefix": "", "emby_prefix": "" }
                }),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        let body: Value = serde_json::from_str(&body_text(resp).await).unwrap();
        assert!(
            body["errors"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["field"] == "api_key")
        );
    }

    #[tokio::test]
    async fn console_is_readonly_and_unknown_section_returns_400() {
        let dir = TempDataDir::new(true);
        let initial = "pan115:\n  request_interval_ms: 1500\n";
        dir.write_config(initial);
        let router = router_for_dir(&dir).await;

        let console_resp = router
            .clone()
            .oneshot(put_json(
                "/api/config/console",
                json!({ "enable": false, "host": "127.0.0.1", "port": 3201 }),
            ))
            .await
            .unwrap();
        assert_eq!(console_resp.status(), StatusCode::FORBIDDEN);
        assert_eq!(fs::read_to_string(dir.config_file()).unwrap(), initial);

        let pan189_resp = router
            .oneshot(put_json("/api/config/pan189", json!({})))
            .await
            .unwrap();
        assert_eq!(pan189_resp.status(), StatusCode::BAD_REQUEST);
        assert_eq!(fs::read_to_string(dir.config_file()).unwrap(), initial);
    }

    #[tokio::test]
    async fn write_creates_missing_config_dir_drops_pan189_and_leaves_no_temp_files() {
        let dir = TempDataDir::new(false);
        assert!(!dir.path().join("config").exists());

        let router = router_for_dir(&dir).await;
        let resp = router
            .clone()
            .oneshot(put_json(
                "/api/config/library",
                json!({ "remote_path": "/media", "local_path": "/strm" }),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(dir.config_file().exists());

        let entries: Vec<_> = fs::read_dir(dir.path().join("config"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["config.yaml".to_owned()]);

        // Write legacy yaml with pan189 + comment, then save another section -> pan189 & comments dropped
        dir.write_config(
            r#"
# legacy comment
pan189:
  username: old
  password: secret
library:
  remote_path: /old
  local_path: /old_local
"#,
        );
        let router2 = router_for_dir(&dir).await;
        let resp2 = router2
            .oneshot(put_json(
                "/api/config/pan115",
                json!({ "request_interval_ms": 2000 }),
            ))
            .await
            .unwrap();
        assert_eq!(resp2.status(), StatusCode::OK);
        let saved_yaml = fs::read_to_string(dir.config_file()).unwrap();
        assert!(!saved_yaml.contains("pan189"));
        assert!(!saved_yaml.contains("legacy comment"));
        let parsed = ConfigManager::try_from(dir.path().to_str().unwrap()).unwrap();
        assert_eq!(parsed.get_pan115_config().get_request_interval_ms(), 2000);
        assert_eq!(parsed.get_library_config().remote_path, "/old");
    }

    #[tokio::test]
    async fn concurrent_section_updates_are_serialized_without_lost_writes() {
        let dir = TempDataDir::new(true);
        dir.write_config("");
        let router = router_for_dir(&dir).await;

        let (r1, r2, r3, r4) = tokio::join!(
            router.clone().oneshot(put_json(
                "/api/config/pan115",
                json!({ "request_interval_ms": 2200 })
            )),
            router.clone().oneshot(put_json(
                "/api/config/library",
                json!({ "remote_path": "/r1", "local_path": "/l1" })
            )),
            router.clone().oneshot(put_json(
                "/api/config/tmdb",
                json!({ "api_key": { "action": "set", "value": "tmdb_concurrent_key" } })
            )),
            router.clone().oneshot(put_json(
                "/api/config/openai",
                json!({
                    "api_key": { "action": "set", "value": "sk-concurrent-key" },
                    "base_url": "https://api.openai.com/v1",
                    "model": "gpt-4o-mini"
                })
            )),
        );

        assert_eq!(r1.unwrap().status(), StatusCode::OK);
        assert_eq!(r2.unwrap().status(), StatusCode::OK);
        assert_eq!(r3.unwrap().status(), StatusCode::OK);
        assert_eq!(r4.unwrap().status(), StatusCode::OK);

        let manager = ConfigManager::try_from(dir.path().to_str().unwrap()).unwrap();
        assert_eq!(manager.get_pan115_config().get_request_interval_ms(), 2200);
        assert_eq!(manager.get_library_config().remote_path, "/r1");
        assert_eq!(manager.get_tmdb_config().api_key, "tmdb_concurrent_key");
        assert_eq!(manager.get_openai_config().api_key, "sk-concurrent-key");
    }

    #[tokio::test]
    async fn pending_restart_sections_tracks_media_server_and_emby_proxy_dynamically() {
        let dir = TempDataDir::new(true);
        dir.write_config("");
        let router = router_for_dir(&dir).await;

        // Writing explicit equivalent defaults should NOT trigger pending restart
        let resp = router
            .clone()
            .oneshot(put_json(
                "/api/config/media_server",
                json!({
                    "host": "0.0.0.0",
                    "port": 3100,
                    "advertise_base_url": "",
                    "strm_path_prefix": "/d"
                }),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body: Value = serde_json::from_str(&body_text(resp).await).unwrap();
        assert_eq!(body["pending_restart_sections"], json!([]));

        // Changing advertise_base_url triggers media_server pending restart
        let resp = router
            .clone()
            .oneshot(put_json(
                "/api/config/media_server",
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
        assert_eq!(body["pending_restart_sections"], json!(["media_server"]));

        // Changing emby_proxy triggers both
        let resp = router
            .clone()
            .oneshot(put_json(
                "/api/config/emby_proxy",
                json!({
                    "enable": true,
                    "host": "0.0.0.0",
                    "port": 8097,
                    "upstream_base_url": "http://127.0.0.1:8096",
                    "api_key": { "action": "clear" }
                }),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body: Value = serde_json::from_str(&body_text(resp).await).unwrap();
        assert_eq!(
            body["pending_restart_sections"],
            json!(["media_server", "emby_proxy"])
        );

        // Reverting both clears pending_restart_sections
        let resp = router
            .clone()
            .oneshot(put_json(
                "/api/config/media_server",
                json!({
                    "host": "0.0.0.0",
                    "port": 3100,
                    "advertise_base_url": null,
                    "strm_path_prefix": "/d"
                }),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let resp = router
            .clone()
            .oneshot(put_json(
                "/api/config/emby_proxy",
                json!({
                    "enable": false,
                    "host": "0.0.0.0",
                    "port": 8097,
                    "upstream_base_url": null,
                    "api_key": { "action": "clear" }
                }),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body: Value = serde_json::from_str(&body_text(resp).await).unwrap();
        assert_eq!(body["pending_restart_sections"], json!([]));
    }

    #[tokio::test]
    async fn whitespace_only_secrets_in_yaml_are_reported_as_unconfigured() {
        let dir = TempDataDir::new(true);
        dir.write_config(
            r#"
tmdb:
  api_key: "   "
emby:
  enable: false
  api_key: "   "
emby_proxy:
  enable: false
  api_key: "   "
"#,
        );
        let router = router_for_dir(&dir).await;
        let resp = router.oneshot(get_req("/api/config")).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let json: Value = serde_json::from_str(&body_text(resp).await).unwrap();
        assert_eq!(
            json["sections"]["tmdb"]["api_key"],
            json!({ "configured": false, "preview": null })
        );
        assert_eq!(
            json["sections"]["emby"]["api_key"],
            json!({ "configured": false, "preview": null })
        );
        assert_eq!(
            json["sections"]["emby_proxy"]["api_key"],
            json!({ "configured": false, "preview": null })
        );
    }
}
