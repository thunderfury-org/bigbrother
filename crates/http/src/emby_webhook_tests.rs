use std::{
    fs,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use chrono::{DateTime, Utc};
use serde_json::json;
use tower::ServiceExt;

use super::*;
use bigbrother_application::ports::{Event, EventPublisher, Message};
use bigbrother_domain::error::AppResult;

#[derive(Clone, Default)]
struct RecordingPublisher {
    events: Arc<Mutex<Vec<Message>>>,
}

impl RecordingPublisher {
    fn messages(&self) -> Vec<Message> {
        self.events.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl EventPublisher for RecordingPublisher {
    async fn publish_raw(&self, event_name: &'static str, payload_json: String) -> AppResult<()> {
        assert_eq!(event_name, Message::NAME);
        let msg: Message = serde_json::from_str(&payload_json)?;
        self.events.lock().unwrap().push(msg);
        Ok(())
    }

    async fn publish_raw_at(
        &self,
        event_name: &'static str,
        payload_json: String,
        _next_attempt_at: DateTime<Utc>,
    ) -> AppResult<()> {
        self.publish_raw(event_name, payload_json).await
    }
}

struct TestHarness {
    dir: std::path::PathBuf,
    coordinator: Arc<ConfigCoordinator>,
    publisher: RecordingPublisher,
    service: EmbyWebhookService,
    router: Router,
}

impl TestHarness {
    fn new(yaml: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "bigbrother-http-emby-webhook-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(dir.join("config")).unwrap();
        let config_path = dir.join("config/config.yaml");
        fs::write(&config_path, yaml).unwrap();
        let startup = bigbrother_config::config::parse_app_config_yaml(yaml).unwrap();
        let coordinator = Arc::new(ConfigCoordinator::new(config_path, startup));
        let publisher = RecordingPublisher::default();
        let service = EmbyWebhookService::new(Arc::new(publisher.clone()));
        let router = router(EmbyWebhookState {
            config_coordinator: Some(coordinator.clone()),
            service: Some(service.clone()),
        });
        Self {
            dir,
            coordinator,
            publisher,
            service,
            router,
        }
    }
}

impl Drop for TestHarness {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn movie_json(id: &str, name: &str) -> String {
    json!({
        "Event": "library.new",
        "Server": { "Id": "srv-1", "Name": "Home" },
        "Item": { "Id": id, "Name": name, "Type": "Movie", "ProductionYear": 2024 }
    })
    .to_string()
}

fn multipart_body(boundary: &str, fields: &[(&str, &str)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, value) in fields {
        out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        out.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
                .as_bytes(),
        );
    }
    out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    out
}

#[tokio::test]
async fn disabled_returns_404_and_hot_reload_flips_enable_and_token_immediately() {
    let harness = TestHarness::new("");

    let req = Request::builder()
        .method("POST")
        .uri("/api/webhooks/emby")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(movie_json("m1", "Dune")))
        .unwrap();
    let resp = harness.router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);

    // Hot-reload enable = true with empty token -> allows unauthenticated requests
    harness
        .coordinator
        .update_section(
            "media.emby",
            json!({
                "server_url": "",
                "api_key": { "action": "keep" },
                "notify": { "enable": false },
                "proxy": { "enable": false, "host": "0.0.0.0", "port": 8097 },
                "webhook": { "enable": true, "token": { "action": "keep" } }
            }),
        )
        .await
        .unwrap();

    let req = Request::builder()
        .method("POST")
        .uri("/api/webhooks/emby")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(movie_json("m1", "Dune")))
        .unwrap();
    let resp = harness.router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(harness.publisher.messages().len(), 1);

    // Hot-reload set token -> missing auth now returns 401
    harness
        .coordinator
        .update_section(
            "media.emby",
            json!({
                "server_url": "",
                "api_key": { "action": "keep" },
                "notify": { "enable": false },
                "proxy": { "enable": false, "host": "0.0.0.0", "port": 8097 },
                "webhook": { "enable": true, "token": { "action": "set", "value": "tok+1/2" } }
            }),
        )
        .await
        .unwrap();

    let req = Request::builder()
        .method("POST")
        .uri("/api/webhooks/emby")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(movie_json("m2", "Arrival")))
        .unwrap();
    let resp = harness.router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    // Clear token -> unauthenticated works again
    harness
        .coordinator
        .update_section(
            "media.emby",
            json!({
                "server_url": "",
                "api_key": { "action": "keep" },
                "notify": { "enable": false },
                "proxy": { "enable": false, "host": "0.0.0.0", "port": 8097 },
                "webhook": { "enable": true, "token": { "action": "clear" } }
            }),
        )
        .await
        .unwrap();
    let req = Request::builder()
        .method("POST")
        .uri("/api/webhooks/emby")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(movie_json("m2", "Arrival")))
        .unwrap();
    let resp = harness.router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(harness.publisher.messages().len(), 2);

    harness.service.shutdown_and_flush().await;
}

#[tokio::test]
async fn token_auth_supports_query_header_bearer_and_rejects_wrong_query_precedence() {
    let harness = TestHarness::new(
        r#"
media:
  emby:
    webhook:
      enable: true
      token: "tok+1/2="
"#,
    );

    let ok_cases = [
        Request::builder()
            .method("POST")
            .uri("/api/webhooks/emby?token=tok%2B1%2F2%3D")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(movie_json("m1", "Movie 1")))
            .unwrap(),
        Request::builder()
            .method("POST")
            .uri("/api/webhooks/emby")
            .header("X-Webhook-Token", "tok+1/2=")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(movie_json("m2", "Movie 2")))
            .unwrap(),
        Request::builder()
            .method("POST")
            .uri("/api/webhooks/emby")
            .header(header::AUTHORIZATION, "Bearer tok+1/2=")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(movie_json("m3", "Movie 3")))
            .unwrap(),
    ];

    for req in ok_cases {
        let resp = harness.router.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
    }

    // Wrong ?token= must NOT fall through to valid header
    let wrong_query = Request::builder()
        .method("POST")
        .uri("/api/webhooks/emby?token=wrong")
        .header("X-Webhook-Token", "tok+1/2=")
        .header(header::AUTHORIZATION, "Bearer tok+1/2=")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(movie_json("m4", "Movie 4")))
        .unwrap();
    let resp = harness.router.clone().oneshot(wrong_query).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    // Blank ?token= or blank X-Webhook-Token must NOT fall through either
    let blank_query = Request::builder()
        .method("POST")
        .uri("/api/webhooks/emby?token=")
        .header("X-Webhook-Token", "tok+1/2=")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(movie_json("m5", "Movie 5")))
        .unwrap();
    assert_eq!(
        harness
            .router
            .clone()
            .oneshot(blank_query)
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );

    let blank_header = Request::builder()
        .method("POST")
        .uri("/api/webhooks/emby")
        .header("X-Webhook-Token", "   ")
        .header(header::AUTHORIZATION, "Bearer tok+1/2=")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(movie_json("m6", "Movie 6")))
        .unwrap();
    assert_eq!(
        harness
            .router
            .clone()
            .oneshot(blank_header)
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );

    // Parse helper accepts numeric IDs and rejects blank/missing Event
    assert!(parse_emby_webhook_payload(br#"{"Item":{"Type":"Movie"}}"#).is_err());
    assert!(parse_emby_webhook_payload(br#"{"Event":"   "}"#).is_err());
    let parsed = parse_emby_webhook_payload(
        br#"{"Event":"library.new","Server":{"Id":42},"Item":{"Id":1001,"SeriesId":900,"Type":"Episode","Genres":null,"ExtraField":true}}"#,
    )
    .unwrap();
    assert_eq!(parsed.server.unwrap().id.as_deref(), Some("42"));
    let item = parsed.item.unwrap();
    assert_eq!(item.id.as_deref(), Some("1001"));
    assert_eq!(item.series_id.as_deref(), Some("900"));
    assert_eq!(item.genres, None);

    assert_eq!(harness.publisher.messages().len(), 3);
    harness.service.shutdown_and_flush().await;
}

#[tokio::test]
async fn parses_multipart_ignores_non_movie_episode_and_enforces_400_and_413() {
    let harness = TestHarness::new(
        r#"
media:
  emby:
    webhook:
      enable: true
"#,
    );

    // Valid multipart with extra field
    let boundary = "----bbtest";
    let body = multipart_body(
        boundary,
        &[
            ("image", "ignored-bytes"),
            ("data", &movie_json("mp-1", "Multipart Movie")),
        ],
    );
    let req = Request::builder()
        .method("POST")
        .uri("/api/webhooks/emby")
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(body))
        .unwrap();
    let resp = harness.router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(harness.publisher.messages().len(), 1);

    // Ignored event & non-Movie/Episode type return 200 without publishing
    for ignored in [
        json!({ "Event": "system.webhooktest" }).to_string(),
        json!({ "Event": "library.new", "Item": { "Type": "Series", "Name": "S" } }).to_string(),
    ] {
        let req = Request::builder()
            .method("POST")
            .uri("/api/webhooks/emby")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(ignored))
            .unwrap();
        let resp = harness.router.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
    }
    assert_eq!(harness.publisher.messages().len(), 1);

    // Malformed payloads return 400
    let bad_json_req = Request::builder()
        .method("POST")
        .uri("/api/webhooks/emby")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{not-json"))
        .unwrap();
    assert_eq!(
        harness
            .router
            .clone()
            .oneshot(bad_json_req)
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );

    let missing_data_body = multipart_body(boundary, &[("other", "value")]);
    let missing_data_req = Request::builder()
        .method("POST")
        .uri("/api/webhooks/emby")
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(missing_data_body))
        .unwrap();
    assert_eq!(
        harness
            .router
            .clone()
            .oneshot(missing_data_req)
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );

    let bad_mp_json_body = multipart_body(boundary, &[("data", "{\"Item\":{}}")]);
    let bad_mp_json_req = Request::builder()
        .method("POST")
        .uri("/api/webhooks/emby")
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(bad_mp_json_body))
        .unwrap();
    assert_eq!(
        harness
            .router
            .clone()
            .oneshot(bad_mp_json_req)
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );

    // Over 1 MiB JSON & multipart return 413
    let oversized_json = format!(
        r#"{{"Event":"library.new","Pad":"{}"}}"#,
        "a".repeat(MAX_WEBHOOK_BODY_BYTES + 16)
    );
    let req_413_json = Request::builder()
        .method("POST")
        .uri("/api/webhooks/emby")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(oversized_json))
        .unwrap();
    assert_eq!(
        harness
            .router
            .clone()
            .oneshot(req_413_json)
            .await
            .unwrap()
            .status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );

    let oversized_mp = multipart_body(
        boundary,
        &[("data", &"b".repeat(MAX_WEBHOOK_BODY_BYTES + 16))],
    );
    let req_413_mp = Request::builder()
        .method("POST")
        .uri("/api/webhooks/emby")
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(oversized_mp))
        .unwrap();
    assert_eq!(
        harness
            .router
            .clone()
            .oneshot(req_413_mp)
            .await
            .unwrap()
            .status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );

    harness.service.shutdown_and_flush().await;
}

#[tokio::test]
async fn config_update_with_auth_failure_still_returns_401_for_oversized_body() {
    let harness = TestHarness::new(
        r#"
media:
  emby:
    webhook:
      enable: true
      token: "strict-secret"
"#,
    );

    let oversized = vec![b'x'; MAX_WEBHOOK_BODY_BYTES + 32];
    let req = Request::builder()
        .method("POST")
        .uri("/api/webhooks/emby")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(oversized))
        .unwrap();
    let resp = harness.router.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    harness.service.shutdown_and_flush().await;
}
