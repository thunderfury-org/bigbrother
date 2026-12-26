use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD as BASE64_STANDARD};
use serde_json::json;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_json, header, header_exists, method, path},
};

use super::*;
use crate::RequestError;

#[tokio::test]
async fn publish_sends_utf8_json_without_auth_and_omits_empty_tags() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/ntfy"))
        .and(header("content-type", "application/json"))
        .and(body_json(json!({
            "topic": "media-alerts",
            "title": "导入完成提醒",
            "message": "第一行\n第二行：已完成",
            "priority": 4
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "msg-abc123",
            "topic": "media-alerts"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let reqs_before = server.received_requests().await.unwrap_or_default().len();
    let client = Client::new(&format!("{}/ntfy/", server.uri()), NtfyAuth::None).unwrap();
    let resp = client
        .publish(&NtfyPublishRequest {
            topic: "media-alerts".to_owned(),
            message: "第一行\n第二行：已完成".to_owned(),
            title: Some("导入完成提醒".to_owned()),
            priority: Some(4),
            tags: Vec::new(),
            click: None,
        })
        .await
        .unwrap();

    assert_eq!(resp.id.as_deref(), Some("msg-abc123"));
    assert_eq!(resp.topic.as_deref(), Some("media-alerts"));
    let reqs = server.received_requests().await.unwrap();
    assert_eq!(reqs.len(), reqs_before + 1);
    assert!(
        reqs[0].headers.get("authorization").is_none(),
        "unexpected Authorization header"
    );
    server.verify().await;
}

#[tokio::test]
async fn publish_sends_bearer_token_and_tags() {
    let server = MockServer::start().await;
    let token = "tk_secret_123456";
    Mock::given(method("POST"))
        .and(path("/"))
        .and(header("authorization", format!("Bearer {token}").as_str()))
        .and(body_json(json!({
            "topic": "ops",
            "title": "BigBrother",
            "message": "hello",
            "priority": 3,
            "tags": ["bell", "media"]
        })))
        .respond_with(ResponseTemplate::new(200).set_body_string(""))
        .expect(1)
        .mount(&server)
        .await;

    let client = Client::new(&server.uri(), NtfyAuth::Bearer(token.to_owned())).unwrap();
    let resp = client
        .publish(&NtfyPublishRequest {
            topic: "ops".to_owned(),
            message: "hello".to_owned(),
            title: Some("BigBrother".to_owned()),
            priority: Some(3),
            tags: vec!["bell".to_owned(), "media".to_owned()],
            click: None,
        })
        .await
        .unwrap();

    assert_eq!(resp, NtfyPublishResponse::default());
    server.verify().await;
}

#[tokio::test]
async fn publish_sends_basic_auth_header_preserving_password_whitespace() {
    let server = MockServer::start().await;
    let password = " pass word ";
    let expected_b64 = BASE64_STANDARD.encode(format!("alice:{password}"));
    Mock::given(method("POST"))
        .and(path("/"))
        .and(header_exists("authorization"))
        .and(header(
            "authorization",
            format!("Basic {expected_b64}").as_str(),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "basic-1",
            "topic": "ops"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let resp = probe_publish(
        &server.uri(),
        &NtfyAuth::Basic {
            username: " alice ".to_owned(),
            password: password.to_owned(),
        },
        &NtfyPublishRequest {
            topic: "ops".to_owned(),
            message: "test".to_owned(),
            title: Some("BigBrother 测试通知".to_owned()),
            priority: Some(2),
            tags: Vec::new(),
            click: None,
        },
    )
    .await
    .unwrap();

    assert_eq!(resp.id.as_deref(), Some("basic-1"));
    server.verify().await;
}

#[tokio::test]
async fn publish_maps_http_statuses_and_timeout_without_retries() {
    let cases = [
        (400, "bad_request"),
        (401, "unauthorized"),
        (403, "unauthorized"),
        (404, "not_found"),
        (413, "bad_request"),
        (429, "too_many_requests"),
        (500, "server_error"),
        (503, "server_error"),
    ];

    for (status, expected) in cases {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/"))
            .respond_with(ResponseTemplate::new(status).set_body_string("boom"))
            .expect(1)
            .mount(&server)
            .await;

        let client = Client::new(&server.uri(), NtfyAuth::None).unwrap();
        let err = client
            .publish(&NtfyPublishRequest {
                topic: "alerts".to_owned(),
                message: "hello".to_owned(),
                title: Some("BigBrother".to_owned()),
                priority: Some(3),
                tags: Vec::new(),
                click: None,
            })
            .await
            .unwrap_err();

        match expected {
            "bad_request" => assert!(
                matches!(err, RequestError::BadRequest(_)),
                "{status}: {err}"
            ),
            "unauthorized" => {
                assert!(matches!(err, RequestError::Unauthorized), "{status}: {err}")
            }
            "not_found" => assert!(matches!(err, RequestError::NotFound(_)), "{status}: {err}"),
            "too_many_requests" => {
                assert!(
                    matches!(err, RequestError::TooManyRequests),
                    "{status}: {err}"
                )
            }
            "server_error" => {
                assert!(
                    matches!(err, RequestError::ServerError(_)),
                    "{status}: {err}"
                )
            }
            _ => unreachable!(),
        }
        server.verify().await;
    }

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_millis(200)))
        .expect(1)
        .mount(&server)
        .await;

    let client =
        Client::with_timeout(&server.uri(), NtfyAuth::None, Duration::from_millis(20)).unwrap();
    let err = client
        .publish(&NtfyPublishRequest {
            topic: "alerts".to_owned(),
            message: "hello".to_owned(),
            title: Some("BigBrother".to_owned()),
            priority: Some(3),
            tags: Vec::new(),
            click: None,
        })
        .await
        .unwrap_err();
    assert!(matches!(err, RequestError::Timeout(_)), "got: {err}");
}

#[tokio::test]
async fn publish_redacts_token_password_basic_base64_and_authorization_header() {
    let server = MockServer::start().await;
    let token = "tk_echoed_secret";
    Mock::given(method("POST"))
        .and(path("/bearer"))
        .respond_with(
            ResponseTemplate::new(500)
                .set_body_string(format!("Authorization: Bearer {token}, raw={token}")),
        )
        .mount(&server)
        .await;

    let bearer_err = Client::new(
        &format!("{}/bearer", server.uri()),
        NtfyAuth::Bearer(token.to_owned()),
    )
    .unwrap()
    .publish(&NtfyPublishRequest {
        topic: "alerts".to_owned(),
        message: "hi".to_owned(),
        title: None,
        priority: None,
        tags: Vec::new(),
        click: None,
    })
    .await
    .unwrap_err()
    .to_string();
    assert!(!bearer_err.contains(token), "token leaked: {bearer_err}");
    assert!(bearer_err.contains("[REDACTED]"));

    let password = "basic-password-987";
    let b64 = BASE64_STANDARD.encode(format!("bob:{password}"));
    Mock::given(method("POST"))
        .and(path("/basic"))
        .respond_with(ResponseTemplate::new(500).set_body_string(format!(
            "echo pw={password}, b64={b64}, Authorization: Basic {b64}"
        )))
        .mount(&server)
        .await;

    let basic_err = Client::new(
        &format!("{}/basic", server.uri()),
        NtfyAuth::Basic {
            username: "bob".to_owned(),
            password: password.to_owned(),
        },
    )
    .unwrap()
    .publish(&NtfyPublishRequest {
        topic: "alerts".to_owned(),
        message: "hi".to_owned(),
        title: None,
        priority: None,
        tags: Vec::new(),
        click: None,
    })
    .await
    .unwrap_err()
    .to_string();
    assert!(
        !basic_err.contains(password),
        "password leaked: {basic_err}"
    );
    assert!(
        !basic_err.contains(&b64),
        "basic base64 leaked: {basic_err}"
    );
    assert!(basic_err.contains("[REDACTED]"));

    let auth_header_msg =
        "upstream failed: authorization: Bearer some-other-val, Basic auth failed";
    let sanitized = redact_ntfy_secrets(auth_header_msg, &NtfyAuth::None);
    assert!(!sanitized.contains("some-other-val"));
    assert!(sanitized.contains("authorization: [REDACTED]"));
    assert!(sanitized.contains("Basic auth failed"));

    let json_auth_msg = r#"{"authorization":"Bearer json-secret-val","note":"Basic auth failed"}"#;
    let json_sanitized = redact_ntfy_secrets(json_auth_msg, &NtfyAuth::None);
    assert!(!json_sanitized.contains("json-secret-val"));
    assert!(json_sanitized.contains(r#""authorization":"[REDACTED]""#));
    assert!(json_sanitized.contains("Basic auth failed"));
}

#[tokio::test]
async fn publish_serializes_click_url_and_omits_blank_click() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/with-click"))
        .and(body_json(json!({
            "topic": "ops",
            "message": "hello",
            "click": "https://t.me/test_channel/42"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "c1" })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/blank-click"))
        .and(body_json(json!({
            "topic": "ops",
            "message": "hello"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "c2" })))
        .expect(1)
        .mount(&server)
        .await;

    Client::new(&format!("{}/with-click", server.uri()), NtfyAuth::None)
        .unwrap()
        .publish(&NtfyPublishRequest {
            topic: "ops".to_owned(),
            message: "hello".to_owned(),
            title: None,
            priority: None,
            tags: Vec::new(),
            click: Some("  https://t.me/test_channel/42  ".to_owned()),
        })
        .await
        .unwrap();

    Client::new(&format!("{}/blank-click", server.uri()), NtfyAuth::None)
        .unwrap()
        .publish(&NtfyPublishRequest {
            topic: "ops".to_owned(),
            message: "hello".to_owned(),
            title: None,
            priority: None,
            tags: Vec::new(),
            click: Some("   ".to_owned()),
        })
        .await
        .unwrap();

    server.verify().await;
}
