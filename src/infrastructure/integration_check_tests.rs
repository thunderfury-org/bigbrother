use std::sync::Arc;

use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{header, method, path, query_param},
};

use super::*;

fn empty_snapshot() -> IntegrationProbeSnapshot {
    IntegrationProbeSnapshot {
        pan1: client::pan1::Client::new("", "", ""),
        tmdb: client::tmdb::Client::with_host("", "http://127.0.0.1:9"),
        openai: OpenaiProbeConfig::default(),
        emby: EmbyProbeConfig::default(),
        telegram: TelegramProbeConfig::default(),
    }
}

fn probe_with(snapshot: IntegrationProbeSnapshot) -> RuntimeIntegrationProbe {
    RuntimeIntegrationProbe::new(Arc::new(move || snapshot.clone()))
}

#[tokio::test]
async fn unconfigured_targets_return_invalid_parameter_with_missing_field_details() {
    let probe = probe_with(empty_snapshot());

    for target in [
        IntegrationTarget::Pan1,
        IntegrationTarget::Tmdb,
        IntegrationTarget::Openai,
        IntegrationTarget::Emby,
        IntegrationTarget::Telegram,
    ] {
        let err = probe.probe(target).await.unwrap_err();
        assert!(
            matches!(err, AppError::InvalidParameter(_)),
            "expected InvalidParameter for {target:?}, got {err:?}"
        );
    }

    let mut partial = empty_snapshot();
    partial.openai = OpenaiProbeConfig {
        api_key: "sk-only".to_owned(),
        base_url: String::new(),
        model: String::new(),
    };
    let err = probe_with(partial)
        .probe(IntegrationTarget::Openai)
        .await
        .unwrap_err();
    match err {
        AppError::InvalidParameter(msg) => {
            assert!(msg.contains("Base URL"));
            assert!(msg.contains("模型名称"));
            assert!(!msg.contains("sk-only"));
        }
        other => panic!("expected InvalidParameter, got {other:?}"),
    }
}

#[tokio::test]
async fn pan1_probe_covers_success_logged_out_uid_zero_missing_marker_and_read_only() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/"))
        .and(header("cookie", "bbs_sid=pan1-secret-cookie"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>var uid = 25729;</html>"))
        .expect(1)
        .mount(&server)
        .await;

    let mut snap = empty_snapshot();
    snap.pan1 = client::pan1::Client::new(&server.uri(), "bbs_sid=pan1-secret-cookie", "");
    let ok = probe_with(snap)
        .probe(IntegrationTarget::Pan1)
        .await
        .unwrap();
    assert!(ok.message.contains("25729"));
    assert_eq!(
        ok.details,
        Some(IntegrationProbeDetails::Pan1 { uid: 25729 })
    );
    server.verify().await;

    // Logged out (var uid = 0) -> Unauthorized
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>var uid = 0;</html>"))
        .mount(&server)
        .await;
    let mut snap = empty_snapshot();
    snap.pan1 = client::pan1::Client::new(&server.uri(), "bbs_sid=expired", "");
    let err = probe_with(snap)
        .probe(IntegrationTarget::Pan1)
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Unauthorized(_)));

    // Missing var uid marker -> ExternalService (not success)
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>maintenance</html>"))
        .mount(&server)
        .await;
    let mut snap = empty_snapshot();
    snap.pan1 = client::pan1::Client::new(&server.uri(), "bbs_sid=any", "");
    let err = probe_with(snap)
        .probe(IntegrationTarget::Pan1)
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::ExternalService(_, false)));
}

#[tokio::test]
async fn tmdb_probe_covers_success_auth_failure_200_error_envelope_and_redaction() {
    let server = MockServer::start().await;
    let secret = "tmdb-secret-key-999";

    Mock::given(method("GET"))
        .and(path("/configuration"))
        .and(query_param("api_key", secret))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "images": { "base_url": "http://image.tmdb.org/t/p/" }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let mut snap = empty_snapshot();
    snap.tmdb = client::tmdb::Client::with_host(secret, &server.uri());
    let ok = probe_with(snap)
        .probe(IntegrationTarget::Tmdb)
        .await
        .unwrap();
    assert!(ok.message.contains("TMDB"));
    assert!(ok.details.is_none());
    server.verify().await;

    // HTTP 401 -> Unauthorized
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/configuration"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let mut snap = empty_snapshot();
    snap.tmdb = client::tmdb::Client::with_host(secret, &server.uri());
    let err = probe_with(snap)
        .probe(IntegrationTarget::Tmdb)
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Unauthorized(_)));

    // HTTP 200 wrapping TMDB success=false & status_code=7 -> Unauthorized
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/configuration"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "success": false,
            "status_code": 7,
            "status_message": "Invalid API key: You must be granted a valid key."
        })))
        .mount(&server)
        .await;
    let mut snap = empty_snapshot();
    snap.tmdb = client::tmdb::Client::with_host(secret, &server.uri());
    let err = probe_with(snap)
        .probe(IntegrationTarget::Tmdb)
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Unauthorized(_)));

    // HTTP 500 echoing secret & query api_key -> ExternalService with redaction
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/configuration"))
        .respond_with(
            ResponseTemplate::new(500).set_body_string(format!("boom api_key={secret} upstream")),
        )
        .mount(&server)
        .await;
    let mut snap = empty_snapshot();
    snap.tmdb = client::tmdb::Client::with_host(secret, &server.uri());
    let err = probe_with(snap)
        .probe(IntegrationTarget::Tmdb)
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::ExternalService(_, true)));
    let msg = err.to_string();
    assert!(!msg.contains(secret), "tmdb secret leaked: {msg}");
    assert!(msg.contains("[REDACTED]"));
}

#[tokio::test]
async fn openai_probe_covers_listed_unlisted_empty_auth_malformed_and_redaction() {
    let server = MockServer::start().await;
    let secret = "sk-openai-secret-12345";

    // Listed model
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .and(header("Authorization", format!("Bearer {secret}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "object": "list",
            "data": [{ "id": "gpt-4o-mini" }, { "id": "gpt-4.1" }]
        })))
        .mount(&server)
        .await;

    let mut snap = empty_snapshot();
    snap.openai = OpenaiProbeConfig {
        api_key: secret.to_owned(),
        base_url: format!("{}/v1/", server.uri()),
        model: "gpt-4o-mini".to_owned(),
    };
    let ok = probe_with(snap)
        .probe(IntegrationTarget::Openai)
        .await
        .unwrap();
    assert_eq!(
        ok.details,
        Some(IntegrationProbeDetails::Openai {
            model: "gpt-4o-mini".to_owned(),
            listed_models_count: Some(2),
            model_listed: Some(true),
        })
    );

    // Unlisted model still succeeds with model_listed = Some(false)
    let mut snap = empty_snapshot();
    snap.openai = OpenaiProbeConfig {
        api_key: secret.to_owned(),
        base_url: format!("{}/v1", server.uri()),
        model: "custom-model".to_owned(),
    };
    let unlisted = probe_with(snap)
        .probe(IntegrationTarget::Openai)
        .await
        .unwrap();
    assert_eq!(
        unlisted.details,
        Some(IntegrationProbeDetails::Openai {
            model: "custom-model".to_owned(),
            listed_models_count: Some(2),
            model_listed: Some(false),
        })
    );
    assert!(unlisted.message.contains("未包含"));

    // Empty models list -> model_listed = None
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "object": "list",
            "data": []
        })))
        .mount(&server)
        .await;
    let mut snap = empty_snapshot();
    snap.openai = OpenaiProbeConfig {
        api_key: secret.to_owned(),
        base_url: format!("{}/v1", server.uri()),
        model: "gpt-4o-mini".to_owned(),
    };
    let empty_res = probe_with(snap)
        .probe(IntegrationTarget::Openai)
        .await
        .unwrap();
    assert_eq!(
        empty_res.details,
        Some(IntegrationProbeDetails::Openai {
            model: "gpt-4o-mini".to_owned(),
            listed_models_count: Some(0),
            model_listed: None,
        })
    );

    // 200 missing data array -> ExternalService
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "status": "ok"
        })))
        .mount(&server)
        .await;
    let mut snap = empty_snapshot();
    snap.openai = OpenaiProbeConfig {
        api_key: secret.to_owned(),
        base_url: format!("{}/v1", server.uri()),
        model: "gpt-4o-mini".to_owned(),
    };
    let err = probe_with(snap)
        .probe(IntegrationTarget::Openai)
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::ExternalService(_, false)));

    // 200 error envelope with invalid_api_key -> Unauthorized
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "error": { "code": "invalid_api_key", "message": "Incorrect API key" }
        })))
        .mount(&server)
        .await;
    let mut snap = empty_snapshot();
    snap.openai = OpenaiProbeConfig {
        api_key: secret.to_owned(),
        base_url: format!("{}/v1", server.uri()),
        model: "gpt-4o-mini".to_owned(),
    };
    let err = probe_with(snap)
        .probe(IntegrationTarget::Openai)
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Unauthorized(_)));

    // 500 echoing secret -> redacted
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(500).set_body_string(format!("bad key {secret}")))
        .mount(&server)
        .await;
    let mut snap = empty_snapshot();
    snap.openai = OpenaiProbeConfig {
        api_key: secret.to_owned(),
        base_url: format!("{}/v1", server.uri()),
        model: "gpt-4o-mini".to_owned(),
    };
    let err = probe_with(snap)
        .probe(IntegrationTarget::Openai)
        .await
        .unwrap_err();
    let msg = err.to_string();
    assert!(matches!(err, AppError::ExternalService(_, true)));
    assert!(!msg.contains(secret), "openai secret leaked: {msg}");
    assert!(msg.contains("[REDACTED]"));
}

#[tokio::test]
async fn emby_probe_covers_disabled_config_success_empty_payload_auth_and_redaction() {
    let server = MockServer::start().await;
    let secret = "emby-secret-key-555";

    Mock::given(method("GET"))
        .and(path("/emby/System/Info"))
        .and(header("X-Emby-Token", secret))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ServerName": "Home Emby",
            "Version": "4.8.10.0",
            "Id": "srv-1"
        })))
        .mount(&server)
        .await;

    let mut snap = empty_snapshot();
    snap.emby = EmbyProbeConfig {
        enable: false,
        server_url: Some(format!("{}/", server.uri())),
        api_key: Some(secret.to_owned()),
    };
    let ok = probe_with(snap)
        .probe(IntegrationTarget::Emby)
        .await
        .unwrap();
    assert!(ok.message.contains("Home Emby"));
    assert!(ok.message.contains("尚未勾选启用"));
    assert_eq!(
        ok.details,
        Some(IntegrationProbeDetails::Emby {
            server_name: Some("Home Emby".to_owned()),
            version: Some("4.8.10.0".to_owned()),
            server_id: Some("srv-1".to_owned()),
            notify_enabled: false,
        })
    );

    // 200 missing ServerName/Version/Id -> ExternalService
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/emby/System/Info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({})))
        .mount(&server)
        .await;
    let mut snap = empty_snapshot();
    snap.emby = EmbyProbeConfig {
        enable: true,
        server_url: Some(server.uri()),
        api_key: Some(secret.to_owned()),
    };
    let err = probe_with(snap)
        .probe(IntegrationTarget::Emby)
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::ExternalService(_, false)));

    // 401 -> Unauthorized; 500 echoing secret -> ExternalService with redaction
    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/emby/System/Info"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let mut snap = empty_snapshot();
    snap.emby = EmbyProbeConfig {
        enable: true,
        server_url: Some(server.uri()),
        api_key: Some(secret.to_owned()),
    };
    let err = probe_with(snap)
        .probe(IntegrationTarget::Emby)
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Unauthorized(_)));

    server.reset().await;
    Mock::given(method("GET"))
        .and(path("/emby/System/Info"))
        .respond_with(ResponseTemplate::new(500).set_body_string(format!("emby err {secret}")))
        .mount(&server)
        .await;
    let mut snap = empty_snapshot();
    snap.emby = EmbyProbeConfig {
        enable: true,
        server_url: Some(server.uri()),
        api_key: Some(secret.to_owned()),
    };
    let err = probe_with(snap)
        .probe(IntegrationTarget::Emby)
        .await
        .unwrap_err();
    let msg = err.to_string();
    assert!(matches!(err, AppError::ExternalService(_, true)));
    assert!(!msg.contains(secret), "emby secret leaked: {msg}");
    assert!(msg.contains("[REDACTED]"));
}

#[tokio::test]
async fn telegram_probe_covers_success_auth_failure_and_redaction() {
    let server = MockServer::start().await;
    let secret = "777666:TG_BOT_SECRET";

    Mock::given(method("GET"))
        .and(path(format!("/bot{secret}/getMe")))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ok": true,
            "result": {
                "id": 777666,
                "is_bot": true,
                "first_name": "Test Bot",
                "username": "test_bot"
            }
        })))
        .mount(&server)
        .await;

    let mut snap = empty_snapshot();
    snap.telegram = TelegramProbeConfig {
        bot_token: secret.to_owned(),
        api_url: Some(server.uri()),
    };
    let ok = probe_with(snap)
        .probe(IntegrationTarget::Telegram)
        .await
        .unwrap();
    assert!(ok.message.contains("@test_bot"));
    assert_eq!(
        ok.details,
        Some(IntegrationProbeDetails::Telegram {
            bot_id: 777666,
            username: Some("test_bot".to_owned()),
            first_name: "Test Bot".to_owned(),
        })
    );

    // 401 -> Unauthorized
    server.reset().await;
    Mock::given(method("GET"))
        .and(path(format!("/bot{secret}/getMe")))
        .respond_with(ResponseTemplate::new(401).set_body_json(serde_json::json!({
            "ok": false,
            "error_code": 401,
            "description": "Unauthorized"
        })))
        .mount(&server)
        .await;
    let mut snap = empty_snapshot();
    snap.telegram = TelegramProbeConfig {
        bot_token: secret.to_owned(),
        api_url: Some(server.uri()),
    };
    let err = probe_with(snap)
        .probe(IntegrationTarget::Telegram)
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Unauthorized(_)));

    // 500 echoing secret -> ExternalService with redaction
    server.reset().await;
    Mock::given(method("GET"))
        .and(path(format!("/bot{secret}/getMe")))
        .respond_with(
            ResponseTemplate::new(500).set_body_string(format!("error on /bot{secret}/getMe")),
        )
        .mount(&server)
        .await;
    let mut snap = empty_snapshot();
    snap.telegram = TelegramProbeConfig {
        bot_token: secret.to_owned(),
        api_url: Some(server.uri()),
    };
    let err = probe_with(snap)
        .probe(IntegrationTarget::Telegram)
        .await
        .unwrap_err();
    let msg = err.to_string();
    assert!(matches!(err, AppError::ExternalService(_, true)));
    assert!(!msg.contains(secret), "telegram token leaked: {msg}");
    assert!(msg.contains("[REDACTED]"));
}
