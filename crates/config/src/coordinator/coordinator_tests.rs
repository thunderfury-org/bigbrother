use std::{
    fs,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use super::*;

#[test]
fn mask_password_never_exposes_preview() {
    assert_eq!(
        mask_password(""),
        SecretStatus {
            configured: false,
            preview: None,
        }
    );
    assert_eq!(
        mask_password("super-secret-password"),
        SecretStatus {
            configured: true,
            preview: None,
        }
    );
}

#[test]
fn mask_secret_handles_short_long_and_unicode_safely() {
    assert_eq!(
        mask_secret(""),
        SecretStatus {
            configured: false,
            preview: None,
        }
    );
    assert_eq!(
        mask_secret("   "),
        SecretStatus {
            configured: false,
            preview: None,
        }
    );
    assert_eq!(
        mask_secret("abcd"),
        SecretStatus {
            configured: true,
            preview: Some("****".to_owned()),
        }
    );
    assert_eq!(
        mask_secret("abcde"),
        SecretStatus {
            configured: true,
            preview: Some("a...e".to_owned()),
        }
    );
    assert_eq!(
        mask_secret("abcdefghij"),
        SecretStatus {
            configured: true,
            preview: Some("ab...ij".to_owned()),
        }
    );
    assert_eq!(
        mask_secret("sk-1234567890abcdef"),
        SecretStatus {
            configured: true,
            preview: Some("sk-1...cdef".to_owned()),
        }
    );
    assert_eq!(
        mask_secret("密钥测试数据内容一二三四五六"),
        SecretStatus {
            configured: true,
            preview: Some("密钥测试...三四五六".to_owned()),
        }
    );
}

#[tokio::test]
async fn reload_handler_receives_previous_and_current_and_read_view_does_not_overwrite_runtime() {
    struct RecordingHandler {
        events: std::sync::Mutex<Vec<(EditableSection, u64, u64)>>,
    }

    #[async_trait::async_trait]
    impl ConfigReloadHandler for RecordingHandler {
        async fn on_section_updated(
            &self,
            section: EditableSection,
            previous: &AppConfig,
            current: &AppConfig,
        ) {
            self.events.lock().unwrap().push((
                section,
                previous.sources.parsers.pan115.get_request_interval_ms(),
                current.sources.parsers.pan115.get_request_interval_ms(),
            ));
        }
    }

    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "bigbrother-coordinator-test-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(dir.join("config")).unwrap();
    let config_path = dir.join("config/config.yaml");
    fs::write(
        &config_path,
        "sources:\n  parsers:\n    pan115:\n      request_interval_ms: 1500\n",
    )
    .unwrap();

    let mut startup = AppConfig::default();
    startup.sources.parsers.pan115.request_interval_ms = 1500;
    let handler = Arc::new(RecordingHandler {
        events: std::sync::Mutex::new(Vec::new()),
    });
    let coordinator =
        ConfigCoordinator::new(config_path.clone(), startup).with_reload_handler(handler.clone());

    // External file edit should be visible in read_view without overwriting current_config()
    fs::write(
        &config_path,
        "sources:\n  parsers:\n    pan115:\n      request_interval_ms: 900\n",
    )
    .unwrap();
    let view = coordinator.read_view().unwrap();
    assert_eq!(
        view.sections.sources.parsers.pan115.request_interval_ms,
        900
    );
    assert_eq!(
        coordinator
            .current_config()
            .sources
            .parsers
            .pan115
            .get_request_interval_ms(),
        1500
    );

    // Saving via update_section invokes reload handler with previous runtime (1500) -> new (2200)
    coordinator
        .update_section(
            "sources.parsers",
            serde_json::json!({ "pan115": { "request_interval_ms": 2200 } }),
        )
        .await
        .unwrap();

    assert_eq!(
        coordinator
            .current_config()
            .sources
            .parsers
            .pan115
            .get_request_interval_ms(),
        2200
    );
    assert_eq!(
        *handler.events.lock().unwrap(),
        vec![(EditableSection::SourcesParsers, 1500, 2200)]
    );

    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn ntfy_channel_crud_applies_tristate_secrets_and_auth_switch_without_restart() {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "bigbrother-coordinator-ntfy-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(dir.join("config")).unwrap();
    let config_path = dir.join("config/config.yaml");
    fs::write(&config_path, "").unwrap();

    let coordinator = ConfigCoordinator::new(config_path.clone(), AppConfig::default());

    let created = coordinator
        .create_notification(serde_json::json!({
            "id": "ntfy-main",
            "name": "主 ntfy",
            "provider": "ntfy",
            "enabled": true,
            "server_url": "",
            "topic": "media-alerts",
            "token": { "action": "set", "value": "tk_secret_token_999" },
            "title": "",
            "priority": 4,
            "tags": [" bell ", "", "media"]
        }))
        .await
        .unwrap();
    assert!(created.pending_restart_sections.is_empty());
    let created_json = serde_json::to_value(&created).unwrap();
    let ch = &created_json["sections"]["notifications"][0];
    assert_eq!(ch["provider"], "ntfy");
    assert_eq!(ch["server_url"], "https://ntfy.sh");
    assert_eq!(ch["title"], "BigBrother");
    assert_eq!(ch["priority"], 4);
    assert_eq!(ch["tags"], serde_json::json!(["bell", "media"]));
    assert_eq!(ch["token"]["configured"], true);
    assert_eq!(ch["token"]["preview"], "tk_s..._999");
    assert_eq!(ch["password"]["configured"], false);
    assert!(ch["password"]["preview"].is_null());

    // Switch from Bearer token to Basic Auth by clearing token and setting username + password
    let updated = coordinator
        .update_notification(
            "ntfy-main",
            serde_json::json!({
                "name": "Basic ntfy",
                "provider": "ntfy",
                "enabled": true,
                "server_url": "https://ntfy.example.com/sub/",
                "topic": "media-ops",
                "token": { "action": "clear" },
                "username": "ops",
                "password": { "action": "set", "value": " pw-secret " },
                "priority": 2
            }),
        )
        .await
        .unwrap();
    assert!(updated.pending_restart_sections.is_empty());
    let updated_json = serde_json::to_value(&updated).unwrap();
    let ch = &updated_json["sections"]["notifications"][0];
    assert_eq!(ch["server_url"], "https://ntfy.example.com/sub");
    assert_eq!(ch["token"]["configured"], false);
    assert!(ch["token"]["preview"].is_null());
    assert_eq!(ch["username"], "ops");
    assert_eq!(ch["password"]["configured"], true);
    assert!(ch["password"]["preview"].is_null());
    assert_eq!(
        coordinator.current_config().notifications[0]
            .ntfy()
            .unwrap()
            .password,
        " pw-secret "
    );

    // Keep password across non-secret update
    coordinator
        .update_notification(
            "ntfy-main",
            serde_json::json!({
                "name": "Basic ntfy v2",
                "provider": "ntfy",
                "password": { "action": "keep" }
            }),
        )
        .await
        .unwrap();
    assert_eq!(
        coordinator.current_config().notifications[0]
            .ntfy()
            .unwrap()
            .password,
        " pw-secret "
    );

    // Switch to no auth
    let cleared = coordinator
        .update_notification(
            "ntfy-main",
            serde_json::json!({
                "name": "Open ntfy",
                "provider": "ntfy",
                "username": "",
                "password": { "action": "clear" }
            }),
        )
        .await
        .unwrap();
    let cleared_json = serde_json::to_value(&cleared).unwrap();
    assert_eq!(
        cleared_json["sections"]["notifications"][0]["password"]["configured"],
        false
    );
    assert_eq!(cleared_json["sections"]["notifications"][0]["username"], "");

    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn ntfy_patch_collects_all_field_errors_and_defaults_empty_server_url() {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "bigbrother-coordinator-ntfy-multierr-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(dir.join("config")).unwrap();
    let config_path = dir.join("config/config.yaml");
    fs::write(&config_path, "").unwrap();

    let coordinator = ConfigCoordinator::new(config_path, AppConfig::default());

    let err = coordinator
        .create_notification(serde_json::json!({
            "id": "ntfy-bad",
            "name": "Bad ntfy",
            "provider": "ntfy",
            "enabled": true,
            "server_url": "ftp://invalid.example",
            "topic": "bad/topic",
            "token": { "action": "set", "value": "tk_1" },
            "username": "alice",
            "password": { "action": "set", "value": "pw" },
            "priority": 9
        }))
        .await
        .unwrap_err();

    match err {
        ConfigUpdateError::Validation(errs) => {
            let fields: Vec<&str> = errs.iter().map(|e| e.field.as_str()).collect();
            assert_eq!(fields, vec!["server_url", "topic", "token", "priority"]);
        }
        other => panic!("expected Validation error, got {other:?}"),
    }

    let ok = coordinator
        .create_notification(serde_json::json!({
            "id": "ntfy-default-url",
            "name": "Default URL",
            "provider": "ntfy",
            "enabled": true,
            "server_url": "   ",
            "topic": "alerts-ok"
        }))
        .await
        .unwrap();
    let ok_json = serde_json::to_value(&ok).unwrap();
    assert_eq!(
        ok_json["sections"]["notifications"][0]["server_url"],
        "https://ntfy.sh"
    );

    let _ = fs::remove_dir_all(dir);
}

#[tokio::test]
async fn media_emby_webhook_updates_without_server_url_masks_token_and_preserves_when_omitted() {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "bigbrother-coordinator-emby-webhook-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(dir.join("config")).unwrap();
    let config_path = dir.join("config/config.yaml");
    fs::write(&config_path, "").unwrap();

    let coordinator = ConfigCoordinator::new(config_path.clone(), AppConfig::default());

    // Enabling webhook does not require server_url or api_key, nor restart
    let updated = coordinator
        .update_section(
            "media.emby",
            serde_json::json!({
                "server_url": "",
                "api_key": { "action": "keep" },
                "notify": { "enable": false },
                "proxy": { "enable": false, "host": "0.0.0.0", "port": 8097 },
                "webhook": {
                    "enable": true,
                    "token": { "action": "set", "value": "  wh_secret_987654321  " }
                }
            }),
        )
        .await
        .unwrap();
    assert!(updated.pending_restart_sections.is_empty());
    let view_json = serde_json::to_value(&updated).unwrap();
    assert_eq!(
        view_json["sections"]["media"]["emby"]["webhook"]["enable"],
        true
    );
    assert_eq!(
        view_json["sections"]["media"]["emby"]["webhook"]["token"]["configured"],
        true
    );
    assert_eq!(
        view_json["sections"]["media"]["emby"]["webhook"]["token"]["preview"],
        "wh_s...4321"
    );
    assert!(!view_json.to_string().contains("wh_secret_987654321"));
    assert_eq!(
        coordinator.current_config().media.emby.get_webhook_token(),
        Some("wh_secret_987654321")
    );

    // Omitting webhook field preserves existing webhook config
    let kept = coordinator
        .update_section(
            "media.emby",
            serde_json::json!({
                "server_url": "",
                "api_key": { "action": "keep" },
                "notify": { "enable": false },
                "proxy": { "enable": false, "host": "0.0.0.0", "port": 8097 }
            }),
        )
        .await
        .unwrap();
    assert!(kept.pending_restart_sections.is_empty());
    assert!(coordinator.current_config().media.emby.is_webhook_enabled());
    assert_eq!(
        coordinator.current_config().media.emby.get_webhook_token(),
        Some("wh_secret_987654321")
    );

    // Empty set fails validation on webhook.token
    let err = coordinator
        .update_section(
            "media.emby",
            serde_json::json!({
                "server_url": "",
                "api_key": { "action": "keep" },
                "notify": { "enable": false },
                "proxy": { "enable": false, "host": "0.0.0.0", "port": 8097 },
                "webhook": {
                    "enable": true,
                    "token": { "action": "set", "value": "   " }
                }
            }),
        )
        .await
        .unwrap_err();
    match err {
        ConfigUpdateError::Validation(errs) => {
            assert!(errs.iter().any(|e| e.field == "webhook.token"));
        }
        other => panic!("expected Validation error, got {other:?}"),
    }

    // Clear token switches back to unconfigured while keeping webhook enabled
    let cleared = coordinator
        .update_section(
            "media.emby",
            serde_json::json!({
                "server_url": "",
                "api_key": { "action": "keep" },
                "notify": { "enable": false },
                "proxy": { "enable": false, "host": "0.0.0.0", "port": 8097 },
                "webhook": {
                    "enable": true,
                    "token": { "action": "clear" }
                }
            }),
        )
        .await
        .unwrap();
    assert!(cleared.pending_restart_sections.is_empty());
    let cleared_json = serde_json::to_value(&cleared).unwrap();
    assert_eq!(
        cleared_json["sections"]["media"]["emby"]["webhook"]["token"]["configured"],
        false
    );
    assert!(cleared_json["sections"]["media"]["emby"]["webhook"]["token"]["preview"].is_null());
    assert_eq!(
        coordinator.current_config().media.emby.get_webhook_token(),
        None
    );

    let _ = fs::remove_dir_all(dir);
}
