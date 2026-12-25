use std::sync::Arc;

use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{header, method, path, query_param},
};

use super::*;

fn empty_snapshot() -> IntegrationProbeSnapshot {
    IntegrationProbeSnapshot {
        sites: HashMap::new(),
        notifications: HashMap::new(),
        source_telegram: TelegramProbeConfig::default(),
        tmdb: client::tmdb::Client::with_host("", "http://127.0.0.1:9"),
        llm: LlmProbeConfig::default(),
        emby: EmbyProbeConfig::default(),
    }
}

fn probe_with(snapshot: IntegrationProbeSnapshot) -> RuntimeIntegrationProbe {
    RuntimeIntegrationProbe::new(Arc::new(move || snapshot.clone()))
}

#[tokio::test]
async fn unconfigured_targets_return_invalid_parameter_with_missing_field_details() {
    let mut snap = empty_snapshot();
    snap.sites.insert(
        "pan1-main".to_owned(),
        SourceSiteProbeConfig::Pan1(client::pan1::Client::new("", "", "")),
    );
    snap.notifications.insert(
        "tg-main".to_owned(),
        NotificationProbeConfig::Telegram(NotificationTelegramProbeConfig::default()),
    );
    let probe = probe_with(snap);

    for target in [
        IntegrationTarget::SourceSite {
            site_id: "pan1-main".to_owned(),
        },
        IntegrationTarget::NotificationChannel {
            channel_id: "tg-main".to_owned(),
        },
        IntegrationTarget::Tmdb,
        IntegrationTarget::Llm,
        IntegrationTarget::Emby,
        IntegrationTarget::SourceTelegram,
    ] {
        let err = probe.probe(target.clone()).await.unwrap_err();
        assert!(
            matches!(err, AppError::InvalidParameter(_)),
            "expected InvalidParameter for {target:?}, got {err:?}"
        );
    }

    let missing_site_err = probe
        .probe(IntegrationTarget::SourceSite {
            site_id: "missing".to_owned(),
        })
        .await
        .unwrap_err();
    assert!(matches!(missing_site_err, AppError::NotFound(_)));

    let missing_channel_err = probe
        .probe(IntegrationTarget::NotificationChannel {
            channel_id: "missing".to_owned(),
        })
        .await
        .unwrap_err();
    assert!(matches!(missing_channel_err, AppError::NotFound(_)));

    let mut partial = empty_snapshot();
    partial.llm = LlmProbeConfig {
        api_key: "sk-only".to_owned(),
        base_url: String::new(),
        model: String::new(),
    };
    let err = probe_with(partial)
        .probe(IntegrationTarget::Llm)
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
    snap.sites.insert(
        "pan1-main".to_owned(),
        SourceSiteProbeConfig::Pan1(client::pan1::Client::new(
            &server.uri(),
            "bbs_sid=pan1-secret-cookie",
            "",
        )),
    );
    let ok = probe_with(snap)
        .probe(IntegrationTarget::SourceSite {
            site_id: "pan1-main".to_owned(),
        })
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
    snap.sites.insert(
        "pan1-main".to_owned(),
        SourceSiteProbeConfig::Pan1(client::pan1::Client::new(
            &server.uri(),
            "bbs_sid=expired",
            "",
        )),
    );
    let err = probe_with(snap)
        .probe(IntegrationTarget::SourceSite {
            site_id: "pan1-main".to_owned(),
        })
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
    snap.sites.insert(
        "pan1-main".to_owned(),
        SourceSiteProbeConfig::Pan1(client::pan1::Client::new(&server.uri(), "bbs_sid=any", "")),
    );
    let err = probe_with(snap)
        .probe(IntegrationTarget::SourceSite {
            site_id: "pan1-main".to_owned(),
        })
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
async fn llm_probe_covers_listed_unlisted_empty_auth_malformed_and_redaction() {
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
    snap.llm = LlmProbeConfig {
        api_key: secret.to_owned(),
        base_url: format!("{}/v1/", server.uri()),
        model: "gpt-4o-mini".to_owned(),
    };
    let ok = probe_with(snap)
        .probe(IntegrationTarget::Llm)
        .await
        .unwrap();
    assert_eq!(
        ok.details,
        Some(IntegrationProbeDetails::Llm {
            model: "gpt-4o-mini".to_owned(),
            listed_models_count: Some(2),
            model_listed: Some(true),
        })
    );

    // Unlisted model still succeeds with model_listed = Some(false)
    let mut snap = empty_snapshot();
    snap.llm = LlmProbeConfig {
        api_key: secret.to_owned(),
        base_url: format!("{}/v1", server.uri()),
        model: "custom-model".to_owned(),
    };
    let unlisted = probe_with(snap)
        .probe(IntegrationTarget::Llm)
        .await
        .unwrap();
    assert_eq!(
        unlisted.details,
        Some(IntegrationProbeDetails::Llm {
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
    snap.llm = LlmProbeConfig {
        api_key: secret.to_owned(),
        base_url: format!("{}/v1", server.uri()),
        model: "gpt-4o-mini".to_owned(),
    };
    let empty_res = probe_with(snap)
        .probe(IntegrationTarget::Llm)
        .await
        .unwrap();
    assert_eq!(
        empty_res.details,
        Some(IntegrationProbeDetails::Llm {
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
    snap.llm = LlmProbeConfig {
        api_key: secret.to_owned(),
        base_url: format!("{}/v1", server.uri()),
        model: "gpt-4o-mini".to_owned(),
    };
    let err = probe_with(snap)
        .probe(IntegrationTarget::Llm)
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
    snap.llm = LlmProbeConfig {
        api_key: secret.to_owned(),
        base_url: format!("{}/v1", server.uri()),
        model: "gpt-4o-mini".to_owned(),
    };
    let err = probe_with(snap)
        .probe(IntegrationTarget::Llm)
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
    snap.llm = LlmProbeConfig {
        api_key: secret.to_owned(),
        base_url: format!("{}/v1", server.uri()),
        model: "gpt-4o-mini".to_owned(),
    };
    let err = probe_with(snap)
        .probe(IntegrationTarget::Llm)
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
    Mock::given(method("GET"))
        .and(path(format!("/bot{secret}/getChat")))
        .and(query_param("chat_id", "-100123456"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ok": true,
            "result": {
                "id": -100123456,
                "type": "supergroup",
                "title": "Ops Group"
            }
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/bot{secret}/getChat")))
        .and(query_param("chat_id", "-100999"))
        .respond_with(ResponseTemplate::new(403).set_body_json(serde_json::json!({
            "ok": false,
            "error_code": 403,
            "description": "Forbidden: bot is not a member of the supergroup chat"
        })))
        .mount(&server)
        .await;

    let mut snap = empty_snapshot();
    snap.source_telegram = TelegramProbeConfig {
        bot_token: secret.to_owned(),
        api_url: Some(server.uri()),
    };
    snap.notifications.insert(
        "tg-main".to_owned(),
        NotificationProbeConfig::Telegram(NotificationTelegramProbeConfig {
            bot_token: secret.to_owned(),
            api_url: Some(server.uri()),
            chat_id: -100123456,
        }),
    );
    snap.notifications.insert(
        "tg-inaccessible".to_owned(),
        NotificationProbeConfig::Telegram(NotificationTelegramProbeConfig {
            bot_token: secret.to_owned(),
            api_url: Some(server.uri()),
            chat_id: -100999,
        }),
    );
    snap.notifications.insert(
        "tg-missing-chat".to_owned(),
        NotificationProbeConfig::Telegram(NotificationTelegramProbeConfig {
            bot_token: secret.to_owned(),
            api_url: Some(server.uri()),
            chat_id: 0,
        }),
    );
    let ok = probe_with(snap.clone())
        .probe(IntegrationTarget::SourceTelegram)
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
    let channel_ok = probe_with(snap.clone())
        .probe(IntegrationTarget::NotificationChannel {
            channel_id: "tg-main".to_owned(),
        })
        .await
        .unwrap();
    assert!(channel_ok.message.contains("@test_bot"));
    assert!(channel_ok.message.contains("Ops Group"));
    assert!(channel_ok.message.contains("-100123456"));

    let inaccessible_err = probe_with(snap.clone())
        .probe(IntegrationTarget::NotificationChannel {
            channel_id: "tg-inaccessible".to_owned(),
        })
        .await
        .unwrap_err();
    assert!(matches!(
        inaccessible_err,
        AppError::ExternalService(_, false)
    ));
    let inaccessible_msg = inaccessible_err.to_string();
    assert!(inaccessible_msg.contains("-100999"));
    assert!(!inaccessible_msg.contains(secret));

    let missing_chat_err = probe_with(snap)
        .probe(IntegrationTarget::NotificationChannel {
            channel_id: "tg-missing-chat".to_owned(),
        })
        .await
        .unwrap_err();
    assert!(matches!(missing_chat_err, AppError::InvalidParameter(_)));
    assert!(missing_chat_err.to_string().contains("Chat ID"));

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
    snap.source_telegram = TelegramProbeConfig {
        bot_token: secret.to_owned(),
        api_url: Some(server.uri()),
    };
    let err = probe_with(snap)
        .probe(IntegrationTarget::SourceTelegram)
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
    snap.source_telegram = TelegramProbeConfig {
        bot_token: secret.to_owned(),
        api_url: Some(server.uri()),
    };
    let err = probe_with(snap)
        .probe(IntegrationTarget::SourceTelegram)
        .await
        .unwrap_err();
    let msg = err.to_string();
    assert!(matches!(err, AppError::ExternalService(_, true)));
    assert!(!msg.contains(secret), "telegram token leaked: {msg}");
    assert!(msg.contains("[REDACTED]"));
}

#[tokio::test]
async fn probe_ntfy_sends_low_priority_test_push_validates_config_and_redacts_errors() {
    use base64::{Engine, engine::general_purpose::STANDARD as BASE64_STANDARD};
    use wiremock::matchers::{body_json, header};

    let server = MockServer::start().await;
    let token = "tk_probe_secret_42";
    Mock::given(method("POST"))
        .and(path("/ntfy"))
        .and(header("authorization", format!("Bearer {token}").as_str()))
        .and(body_json(serde_json::json!({
            "topic": "media-test",
            "title": "BigBrother 测试通知",
            "message": "BigBrother ntfy 通知渠道连通性测试成功",
            "priority": 2
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "id": "probe-msg-1",
            "topic": "media-test"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let mut snap = empty_snapshot();
    snap.notifications.insert(
        "ntfy-ok".to_owned(),
        NotificationProbeConfig::Ntfy(NotificationNtfyProbeConfig {
            server_url: format!("{}/ntfy/", server.uri()),
            topic: "media-test".to_owned(),
            token: token.to_owned(),
            username: String::new(),
            password: String::new(),
        }),
    );
    snap.notifications.insert(
        "ntfy-missing-topic".to_owned(),
        NotificationProbeConfig::Ntfy(NotificationNtfyProbeConfig {
            server_url: server.uri(),
            topic: "   ".to_owned(),
            ..Default::default()
        }),
    );
    snap.notifications.insert(
        "ntfy-bad-topic".to_owned(),
        NotificationProbeConfig::Ntfy(NotificationNtfyProbeConfig {
            server_url: server.uri(),
            topic: "bad/topic".to_owned(),
            ..Default::default()
        }),
    );
    snap.notifications.insert(
        "ntfy-bad-url".to_owned(),
        NotificationProbeConfig::Ntfy(NotificationNtfyProbeConfig {
            server_url: "ftp://invalid".to_owned(),
            topic: "media-test".to_owned(),
            ..Default::default()
        }),
    );
    snap.notifications.insert(
        "ntfy-conflict-auth".to_owned(),
        NotificationProbeConfig::Ntfy(NotificationNtfyProbeConfig {
            server_url: server.uri(),
            topic: "media-test".to_owned(),
            token: "tk".to_owned(),
            username: "u".to_owned(),
            password: "p".to_owned(),
        }),
    );
    snap.notifications.insert(
        "ntfy-incomplete-basic".to_owned(),
        NotificationProbeConfig::Ntfy(NotificationNtfyProbeConfig {
            server_url: server.uri(),
            topic: "media-test".to_owned(),
            username: "u".to_owned(),
            ..Default::default()
        }),
    );

    let ok = probe_with(snap.clone())
        .probe(IntegrationTarget::NotificationChannel {
            channel_id: "ntfy-ok".to_owned(),
        })
        .await
        .unwrap();
    assert!(ok.message.contains("media-test"));
    assert!(ok.message.contains("probe-msg-1"));
    assert_eq!(
        ok.details,
        Some(IntegrationProbeDetails::Ntfy {
            server_url: format!("{}/ntfy", server.uri()),
            topic: "media-test".to_owned(),
            message_id: Some("probe-msg-1".to_owned()),
        })
    );
    server.verify().await;

    for invalid_id in [
        "ntfy-missing-topic",
        "ntfy-bad-topic",
        "ntfy-bad-url",
        "ntfy-conflict-auth",
        "ntfy-incomplete-basic",
    ] {
        let err = probe_with(snap.clone())
            .probe(IntegrationTarget::NotificationChannel {
                channel_id: invalid_id.to_owned(),
            })
            .await
            .unwrap_err();
        assert!(
            matches!(err, AppError::InvalidParameter(_)),
            "{invalid_id}: {err}"
        );
    }

    // 401 -> Unauthorized
    server.reset().await;
    Mock::given(method("POST"))
        .and(path("/ntfy"))
        .respond_with(ResponseTemplate::new(401).set_body_string("unauthorized"))
        .expect(1)
        .mount(&server)
        .await;
    let err_401 = probe_with(snap.clone())
        .probe(IntegrationTarget::NotificationChannel {
            channel_id: "ntfy-ok".to_owned(),
        })
        .await
        .unwrap_err();
    assert!(matches!(err_401, AppError::Unauthorized(_)));
    server.verify().await;

    // 500 echoing basic password and base64 -> ExternalService with redaction and no retry
    let password = "probe-basic-password-777";
    let b64 = BASE64_STANDARD.encode(format!("alice:{password}"));
    server.reset().await;
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(500).set_body_string(format!(
            "fail pw={password} b64={b64} Authorization: Basic {b64}"
        )))
        .expect(1)
        .mount(&server)
        .await;
    snap.notifications.insert(
        "ntfy-basic-err".to_owned(),
        NotificationProbeConfig::Ntfy(NotificationNtfyProbeConfig {
            server_url: server.uri(),
            topic: "media-test".to_owned(),
            token: String::new(),
            username: "alice".to_owned(),
            password: password.to_owned(),
        }),
    );
    let err_500 = probe_with(snap)
        .probe(IntegrationTarget::NotificationChannel {
            channel_id: "ntfy-basic-err".to_owned(),
        })
        .await
        .unwrap_err();
    let msg = err_500.to_string();
    assert!(matches!(err_500, AppError::ExternalService(_, true)));
    assert!(!msg.contains(password), "password leaked: {msg}");
    assert!(!msg.contains(&b64), "base64 leaked: {msg}");
    assert!(msg.contains("[REDACTED]"));
    server.verify().await;
}
