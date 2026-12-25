use super::*;
use axum::http::StatusCode;
use wiremock::{
    Match, Mock, MockServer, Request, ResponseTemplate,
    matchers::{body_string, header, method, path, query_param},
};

#[tokio::test]
async fn transparent_proxy_forwards_root_paths() {
    let upstream = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/System/Info"))
        .respond_with(ResponseTemplate::new(200).set_body_string("emby-ok"))
        .mount(&upstream)
        .await;

    let ctx = EmbyProxyContext::new(
        upstream.uri(),
        None,
        "http://bb.example:3100".to_string(),
        "/d".to_string(),
        fake_resolver(),
    )
    .unwrap();
    let app = new_router(ctx);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let response = reqwest::get(format!("http://{addr}/System/Info"))
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.text().await.unwrap(), "emby-ok");

    server.abort();
}

#[tokio::test]
async fn transparent_proxy_preserves_encoded_path_segments() {
    let upstream = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/Videos/a%2Fb/stream"))
        .respond_with(ResponseTemplate::new(200).set_body_string("encoded-ok"))
        .mount(&upstream)
        .await;

    let ctx = EmbyProxyContext::new(
        upstream.uri(),
        None,
        "http://bb.example:3100".to_string(),
        "/d".to_string(),
        fake_resolver(),
    )
    .unwrap();
    let app = new_router(ctx);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let response = reqwest::get(format!("http://{addr}/Videos/a%2Fb/stream"))
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.text().await.unwrap(), "encoded-ok");

    server.abort();
}

#[tokio::test]
async fn transparent_proxy_keeps_double_slash_paths_on_configured_upstream() {
    let upstream = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("//evil.example/System/Info"))
        .respond_with(ResponseTemplate::new(200).set_body_string("still-upstream"))
        .mount(&upstream)
        .await;

    let addr = spawn_proxy(upstream.uri()).await;
    let response = reqwest::get(format!("http://{addr}//evil.example/System/Info"))
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.text().await.unwrap(), "still-upstream");
}

#[tokio::test]
async fn transparent_proxy_forwards_request_and_response_parts() {
    let upstream = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/Items/42"))
        .and(query_param("api_key", "secret"))
        .and(query_param("format", "json"))
        .and(header("x-emby-client", "bigbrother-test"))
        .and(body_string(r#"{"name":"movie"}"#))
        .respond_with(
            ResponseTemplate::new(201)
                .insert_header("x-emby-result", "created")
                .set_body_string("created-ok"),
        )
        .mount(&upstream)
        .await;

    let addr = spawn_proxy(upstream.uri()).await;
    let response = reqwest::Client::new()
        .post(format!("http://{addr}/Items/42?api_key=secret&format=json"))
        .header("host", "bb.example")
        .header("x-emby-client", "bigbrother-test")
        .body(r#"{"name":"movie"}"#)
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::CREATED);
    assert_eq!(response.headers().get("x-emby-result").unwrap(), "created");
    assert_eq!(response.text().await.unwrap(), "created-ok");
}

#[tokio::test]
async fn transparent_proxy_maps_upstream_connection_errors_to_bad_gateway() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);

    let addr = spawn_proxy(upstream).await;
    let response = reqwest::get(format!("http://{addr}/System/Info"))
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
}

#[tokio::test]
async fn transparent_proxy_preserves_upstream_redirects() {
    let upstream = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/redirect-me"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", "/target")
                .set_body_string("redirecting"),
        )
        .mount(&upstream)
        .await;

    let addr = spawn_proxy(upstream.uri()).await;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let response = client
        .get(format!("http://{addr}/redirect-me"))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(response.headers().get("location").unwrap(), "/target");
    assert_eq!(response.text().await.unwrap(), "redirecting");
}

#[tokio::test]
async fn transparent_proxy_drops_request_headers_named_by_connection() {
    let upstream = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/System/Info"))
        .and(HeaderAbsent("connection"))
        .and(HeaderAbsent("x-internal"))
        .respond_with(ResponseTemplate::new(200).set_body_string("filtered"))
        .mount(&upstream)
        .await;

    let addr = spawn_proxy(upstream.uri()).await;
    let response = reqwest::Client::new()
        .get(format!("http://{addr}/System/Info"))
        .header("connection", "x-internal")
        .header("x-internal", "secret")
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.text().await.unwrap(), "filtered");
}

#[tokio::test]
async fn transparent_proxy_drops_response_headers_named_by_connection() {
    let upstream = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/System/Info"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("connection", "x-internal")
                .insert_header("x-internal", "secret")
                .set_body_string("filtered"),
        )
        .mount(&upstream)
        .await;

    let addr = spawn_proxy(upstream.uri()).await;
    let response = reqwest::get(format!("http://{addr}/System/Info"))
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert!(response.headers().get("connection").is_none());
    assert!(response.headers().get("x-internal").is_none());
    assert_eq!(response.text().await.unwrap(), "filtered");
}

#[tokio::test]
async fn playback_info_response_is_rewritten_for_bigbrother_strm() {
    let upstream = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/emby/Items/7/PlaybackInfo"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "MediaSources": [{
                "Id": "mediasource_42",
                "ItemId": "7",
                "Path": "http://bb.example:3100/d/movies/Inception.mkv?file_id=42",
                "DirectStreamUrl": "/Videos/7/stream?MediaSourceId=mediasource_42&X-Emby-Token=token",
                "SupportsDirectPlay": false,
                "SupportsTranscoding": true,
                "TranscodingUrl": "/Videos/7/master.m3u8"
            }]
        })))
        .mount(&upstream)
        .await;

    let addr = spawn_proxy(upstream.uri()).await;
    let response = reqwest::Client::new()
        .post(format!("http://{addr}/emby/Items/7/PlaybackInfo"))
        .send()
        .await
        .unwrap();
    let json: serde_json::Value = response.json().await.unwrap();

    assert_eq!(json["MediaSources"][0]["SupportsDirectPlay"], true);
    assert_eq!(json["MediaSources"][0]["SupportsTranscoding"], false);
    assert_eq!(
        json["MediaSources"][0]["DirectStreamUrl"],
        "/Videos/7/stream?MediaSourceId=mediasource_42&Static=true&X-Emby-Token=token"
    );
    assert!(json["MediaSources"][0].get("TranscodingUrl").is_none());
}

#[tokio::test]
async fn video_stream_redirects_for_bigbrother_strm() {
    let upstream = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("Ids", "7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "Items": [{
                "MediaSources": [{
                    "Id": "mediasource_42",
                    "Path": "http://bb.example:3100/d/movie.mkv?file_id=42"
                }]
            }]
        })))
        .mount(&upstream)
        .await;

    let addr = spawn_proxy_with_api_key(upstream.uri(), Some("server-api-key".to_string())).await;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let response = client
        .get(format!(
            "http://{addr}/emby/Videos/7/stream?MediaSourceId=mediasource_42"
        ))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(
        response.headers().get("location").unwrap(),
        "https://download.example/video.mkv"
    );
}

#[tokio::test]
async fn video_stream_uses_request_token_for_item_lookup_when_server_key_is_absent() {
    let upstream = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/Items"))
        .and(query_param("Ids", "7"))
        .and(query_param("X-Emby-Token", "user-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "Items": [{
                "MediaSources": [{
                    "Id": "mediasource_42",
                    "Path": "http://bb.example:3100/d/movie.mkv?file_id=42"
                }]
            }]
        })))
        .mount(&upstream)
        .await;

    let addr = spawn_proxy(upstream.uri()).await;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let response = client
        .get(format!(
            "http://{addr}/emby/Videos/7/stream?MediaSourceId=mediasource_42&X-Emby-Token=user-token"
        ))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(
        response.headers().get("location").unwrap(),
        "https://download.example/video.mkv"
    );
}

async fn spawn_proxy(upstream_uri: String) -> std::net::SocketAddr {
    spawn_proxy_with_api_key(upstream_uri, None).await
}

async fn spawn_proxy_with_api_key(
    upstream_uri: String,
    api_key: Option<String>,
) -> std::net::SocketAddr {
    let ctx = EmbyProxyContext::new(
        upstream_uri,
        api_key,
        "http://bb.example:3100".to_string(),
        "/d".to_string(),
        fake_resolver(),
    )
    .unwrap();
    let app = new_router(ctx);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    addr
}

struct HeaderAbsent(&'static str);

impl Match for HeaderAbsent {
    fn matches(&self, request: &Request) -> bool {
        !request.headers.contains_key(self.0)
    }
}

#[derive(Clone)]
struct FakeResolver;

impl DownloadUrlResolver for FakeResolver {
    fn resolve_download_url(
        &self,
        _target: StrmTarget,
        _user_agent: Option<String>,
    ) -> BoxFuture<'static, AppResult<String>> {
        Box::pin(async { Ok("https://download.example/video.mkv".to_string()) })
    }
}

fn fake_resolver() -> FakeResolver {
    FakeResolver
}
