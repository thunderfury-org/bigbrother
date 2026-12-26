use std::sync::{Arc, Mutex, atomic::AtomicU64};

use axum::{Router, body::Body, http::Request, routing::get};
use tower::ServiceExt;
use tracing::{Event, Id, Metadata, Subscriber, span};

use super::{LogLayer, redact_uri_for_log};

#[derive(Clone, Default)]
struct CaptureMessages(Arc<Mutex<Vec<String>>>);

impl CaptureMessages {
    fn messages(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
}

struct MessageVisitor<'a>(&'a mut String);

impl tracing::field::Visit for MessageVisitor<'_> {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            *self.0 = format!("{value:?}");
        }
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "message" {
            *self.0 = value.to_owned();
        }
    }
}

struct CapturingSubscriber {
    messages: CaptureMessages,
    next_id: AtomicU64,
}

impl CapturingSubscriber {
    fn new(messages: CaptureMessages) -> Self {
        Self {
            messages,
            next_id: AtomicU64::new(1),
        }
    }
}

impl Subscriber for CapturingSubscriber {
    fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _span: &span::Attributes<'_>) -> Id {
        let id = self
            .next_id
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Id::from_u64(id)
    }

    fn record(&self, _span: &Id, _values: &span::Record<'_>) {}

    fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut message = String::new();
        event.record(&mut MessageVisitor(&mut message));
        self.messages.0.lock().unwrap().push(message);
    }

    fn enter(&self, _span: &Id) {}

    fn exit(&self, _span: &Id) {}
}

#[test]
fn redact_uri_for_log_masks_sensitive_query_params_and_preserves_others() {
    let cases = [
        (
            "/api/webhooks/emby?token=super-secret-123",
            "/api/webhooks/emby?token=[REDACTED]",
        ),
        (
            "/api/webhooks/emby?foo=bar&%74oken=encoded-secret&baz=1",
            "/api/webhooks/emby?foo=bar&%74oken=[REDACTED]&baz=1",
        ),
        (
            "/emby/Videos/7/stream?MediaSourceId=ms1&X-Emby-Token=emby-tok&api_key=k1",
            "/emby/Videos/7/stream?MediaSourceId=ms1&X-Emby-Token=[REDACTED]&api_key=[REDACTED]",
        ),
        (
            "/api/test?access_token=at&secret=sec&password=pw&token=t1&token=t2",
            "/api/test?access_token=[REDACTED]&secret=[REDACTED]&password=[REDACTED]&token=[REDACTED]&token=[REDACTED]",
        ),
        ("/api/config", "/api/config"),
        ("/api/config?section=media", "/api/config?section=media"),
    ];

    for (raw, expected) in cases {
        let uri: axum::http::Uri = raw.parse().unwrap();
        assert_eq!(redact_uri_for_log(&uri), expected, "raw: {raw}");
    }
}

#[tokio::test]
async fn log_middleware_redacts_query_token_and_referer_in_emitted_log() {
    let capture = CaptureMessages::default();
    let subscriber = CapturingSubscriber::new(capture.clone());

    let app = Router::new()
        .route("/api/webhooks/emby", get(|| async { "ok" }))
        .layer(LogLayer);

    let req = Request::builder()
        .uri("/api/webhooks/emby?token=plain-secret-xyz&mode=test")
        .header(
            "referer",
            "http://example.local/settings?api_key=referer-secret-999&tab=media",
        )
        .body(Body::empty())
        .unwrap();

    let response =
        tracing::instrument::WithSubscriber::with_subscriber(app.oneshot(req), subscriber)
            .await
            .unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);

    let messages = capture.messages();
    assert_eq!(messages.len(), 1, "messages: {messages:?}");
    let line = &messages[0];
    assert!(line.contains("token=[REDACTED]"), "{line}");
    assert!(line.contains("mode=test"), "{line}");
    assert!(line.contains("api_key=[REDACTED]"), "{line}");
    assert!(line.contains("tab=media"), "{line}");
    assert!(!line.contains("plain-secret-xyz"), "{line}");
    assert!(!line.contains("referer-secret-999"), "{line}");
}
