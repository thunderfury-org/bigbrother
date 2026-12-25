use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use wiremock::{
    Mock, MockServer, Request, Respond, ResponseTemplate,
    matchers::{method, path},
};

use super::{
    MAX_TELEGRAM_DOCUMENT_BYTES, TelegramDocumentStage, download_tg_document_bytes,
    download_tg_document_bytes_with_retries, validate_stage_key,
};
use bigbrother_domain::error::AppError;

static TEST_STAGE_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempStageDir {
    path: PathBuf,
}

impl TempStageDir {
    fn new() -> Self {
        let idx = TEST_STAGE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "bigbrother-doc-stage-test-{}-{idx}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempStageDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[tokio::test]
async fn stage_write_read_and_remove_round_trip() {
    let temp = TempStageDir::new();
    let stage = TelegramDocumentStage::new(temp.path());
    let payload = br#"{"commonPath":"/demo","files":[]}"#;

    let key = stage.write_bytes(payload).await.unwrap();
    assert!(!key.ends_with(".tmp"));
    validate_stage_key(&key).unwrap();

    let staged_dir = temp.path().join("telegram_documents");
    assert!(staged_dir.join(&key).is_file());
    assert!(!staged_dir.join(format!("{key}.tmp")).exists());

    assert_eq!(
        stage.read_bytes(&key).await.unwrap(),
        Some(payload.to_vec())
    );

    stage.remove(&key).await;
    assert!(!staged_dir.join(&key).exists());
    assert_eq!(stage.read_bytes(&key).await.unwrap(), None);

    // Removing an already-missing key is idempotent
    stage.remove(&key).await;
}

#[tokio::test]
async fn validate_stage_key_rejects_traversal_and_special_characters() {
    let temp = TempStageDir::new();
    let stage = TelegramDocumentStage::new(temp.path());

    for invalid in [
        "",
        "../secret.yaml",
        "sub/file.bin",
        ".hidden",
        "a\\b",
        "bad key.bin",
        "foo..bar.bin",
    ] {
        assert!(
            matches!(
                validate_stage_key(invalid),
                Err(AppError::InvalidParameter(_))
            ),
            "expected invalid key rejection for {invalid:?}"
        );
        assert!(
            matches!(
                stage.read_bytes(invalid).await,
                Err(AppError::InvalidParameter(_))
            ),
            "expected read_bytes rejection for {invalid:?}"
        );
    }
}

#[tokio::test]
async fn download_tg_document_bytes_rejects_oversized_metadata_and_streamed_body() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/bot111:tok/GetFile"))
        .respond_with(|request: &Request| {
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap_or_default();
            let file_id = body
                .get("file_id")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let (file_size, file_path) = match file_id {
                "meta-too-big" => (MAX_TELEGRAM_DOCUMENT_BYTES + 1, "meta_big.json"),
                _ => (16, "stream_big.json"),
            };
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "ok": true,
                "result": {
                    "file_id": file_id,
                    "file_unique_id": format!("uniq-{file_id}"),
                    "file_size": file_size,
                    "file_path": file_path
                }
            }))
        })
        .expect(2)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/file/bot111:tok/meta_big.json"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;

    let oversized_body = vec![b'a'; (MAX_TELEGRAM_DOCUMENT_BYTES as usize) + 1];
    Mock::given(method("GET"))
        .and(path("/file/bot111:tok/stream_big.json"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(oversized_body))
        .expect(1)
        .mount(&server)
        .await;

    let bot = teloxide::Bot::new("111:tok").set_api_url(url::Url::parse(&server.uri()).unwrap());

    let meta_err = download_tg_document_bytes(&bot, "meta-too-big", "meta_big.json")
        .await
        .unwrap_err();
    assert!(matches!(meta_err, AppError::InvalidParameter(_)));
    assert!(!meta_err.is_retryable());
    assert!(meta_err.to_string().contains("10MB limit"));

    let stream_err = download_tg_document_bytes(&bot, "stream-too-big", "stream_big.json")
        .await
        .unwrap_err();
    assert!(matches!(stream_err, AppError::InvalidParameter(_)));
    assert!(!stream_err.is_retryable());
    assert!(stream_err.to_string().contains("10MB limit"));

    server.verify().await;
}

#[tokio::test]
async fn download_tg_document_bytes_with_retries_retries_only_retryable_errors() {
    struct RetryThenOkResponder {
        attempts: Arc<AtomicUsize>,
        kind: &'static str,
    }

    impl Respond for RetryThenOkResponder {
        fn respond(&self, _request: &Request) -> ResponseTemplate {
            let attempt = self.attempts.fetch_add(1, Ordering::SeqCst);
            match self.kind {
                "get_file_rate_limit" if attempt == 0 => {
                    ResponseTemplate::new(429).set_body_json(serde_json::json!({
                        "ok": false,
                        "error_code": 429,
                        "description": "Too Many Requests: retry later",
                        "parameters": { "retry_after": 0 }
                    }))
                }
                "get_file_rate_limit" => {
                    ResponseTemplate::new(200).set_body_json(serde_json::json!({
                        "ok": true,
                        "result": {
                            "file_id": "doc-retry-429",
                            "file_unique_id": "uniq-429",
                            "file_size": 31,
                            "file_path": "ok_after_429.json"
                        }
                    }))
                }
                "download_500" if attempt == 0 => ResponseTemplate::new(500),
                _ => ResponseTemplate::new(200)
                    .set_body_string(r#"{"commonPath":"/demo","files":[]}"#),
            }
        }
    }

    // 1. Retries DownloadError::Network (HTTP 500 on file download) then succeeds
    let server_dl = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/bot111:tok/GetFile"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "ok": true,
            "result": {
                "file_id": "doc-retry-dl",
                "file_unique_id": "uniq-dl",
                "file_size": 31,
                "file_path": "retry_dl.json"
            }
        })))
        .expect(2)
        .mount(&server_dl)
        .await;
    let dl_attempts = Arc::new(AtomicUsize::new(0));
    Mock::given(method("GET"))
        .and(path("/file/bot111:tok/retry_dl.json"))
        .respond_with(RetryThenOkResponder {
            attempts: dl_attempts.clone(),
            kind: "download_500",
        })
        .expect(2)
        .mount(&server_dl)
        .await;

    let bot_dl =
        teloxide::Bot::new("111:tok").set_api_url(url::Url::parse(&server_dl.uri()).unwrap());
    let bytes = download_tg_document_bytes_with_retries(
        &bot_dl,
        "doc-retry-dl",
        "retry_dl.json",
        &[Duration::from_millis(5), Duration::from_millis(5)],
    )
    .await
    .unwrap();
    assert_eq!(bytes, br#"{"commonPath":"/demo","files":[]}"#);
    assert_eq!(dl_attempts.load(Ordering::SeqCst), 2);
    server_dl.verify().await;

    // 2. Retries RequestError::RetryAfter (429 on GetFile) then succeeds
    let server_429 = MockServer::start().await;
    let rate_attempts = Arc::new(AtomicUsize::new(0));
    Mock::given(method("POST"))
        .and(path("/bot111:tok/GetFile"))
        .respond_with(RetryThenOkResponder {
            attempts: rate_attempts.clone(),
            kind: "get_file_rate_limit",
        })
        .expect(2)
        .mount(&server_429)
        .await;
    Mock::given(method("GET"))
        .and(path("/file/bot111:tok/ok_after_429.json"))
        .respond_with(
            ResponseTemplate::new(200).set_body_string(r#"{"commonPath":"/demo","files":[]}"#),
        )
        .expect(1)
        .mount(&server_429)
        .await;

    let bot_429 =
        teloxide::Bot::new("111:tok").set_api_url(url::Url::parse(&server_429.uri()).unwrap());
    let bytes_429 = download_tg_document_bytes_with_retries(
        &bot_429,
        "doc-retry-429",
        "ok_after_429.json",
        &[Duration::from_millis(5)],
    )
    .await
    .unwrap();
    assert_eq!(bytes_429, br#"{"commonPath":"/demo","files":[]}"#);
    assert_eq!(rate_attempts.load(Ordering::SeqCst), 2);
    server_429.verify().await;

    // 3. Does NOT retry permanent Telegram API errors (400 Bad Request)
    let server_perm = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/bot111:tok/GetFile"))
        .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
            "ok": false,
            "error_code": 400,
            "description": "Bad Request: invalid file_id"
        })))
        .expect(1)
        .mount(&server_perm)
        .await;

    let bot_perm =
        teloxide::Bot::new("111:tok").set_api_url(url::Url::parse(&server_perm.uri()).unwrap());
    let err = download_tg_document_bytes_with_retries(
        &bot_perm,
        "doc-bad",
        "bad.json",
        &[Duration::from_millis(5), Duration::from_millis(5)],
    )
    .await
    .unwrap_err();
    assert!(!err.is_retryable());
    server_perm.verify().await;
}

#[tokio::test]
async fn cleanup_stale_temp_files_removes_only_aged_tmp_files() {
    let temp = TempStageDir::new();
    let stage = TelegramDocumentStage::new(temp.path());

    // Missing stage dir returns 0 cleanly
    assert_eq!(
        stage
            .cleanup_stale_temp_files(Duration::from_secs(60))
            .await
            .unwrap(),
        0
    );

    let key = stage.write_bytes(b"{\"files\":[]}").await.unwrap();
    let staged_dir = temp.path().join("telegram_documents");
    let stale_tmp = staged_dir.join("orphan.bin.tmp");
    fs::write(&stale_tmp, b"partial").unwrap();

    // Fresh .tmp file is untouched by 1-hour threshold
    assert_eq!(
        stage
            .cleanup_stale_temp_files(Duration::from_secs(3600))
            .await
            .unwrap(),
        0
    );
    assert!(stale_tmp.exists());

    tokio::time::sleep(Duration::from_millis(25)).await;
    assert_eq!(
        stage
            .cleanup_stale_temp_files(Duration::from_millis(10))
            .await
            .unwrap(),
        1
    );
    assert!(!stale_tmp.exists());
    assert!(staged_dir.join(&key).exists());
}

#[test]
fn teloxide_download_io_err_maps_to_non_retryable_internal() {
    let error = super::map_teloxide_download_err(teloxide::DownloadError::Io(Arc::new(
        std::io::Error::other("disk full"),
    )));
    assert!(matches!(error, AppError::Internal(_)));
    assert!(!error.is_retryable());
}
