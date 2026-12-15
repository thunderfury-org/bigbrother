use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use super::*;

#[derive(Clone, Default)]
struct FakeCache {
    stored: Arc<Mutex<HashMap<String, String>>>,
}

impl FakeCache {
    fn with_download_url(drive_id: &str, file_id: &str, url: &str) -> Self {
        let cache = Self::default();
        cache.stored.lock().unwrap().insert(
            build_download_url_cache_key(drive_id, file_id, None),
            url.to_owned(),
        );
        cache
    }
}

#[async_trait::async_trait]
impl DownloadUrlCache for FakeCache {
    async fn get_download_url(&self, key: &str) -> AppResult<Option<String>> {
        Ok(self.stored.lock().unwrap().get(key).cloned())
    }

    async fn set_download_url(&self, key: &str, url: &str, _ttl: Duration) -> AppResult<()> {
        self.stored
            .lock()
            .unwrap()
            .insert(key.to_owned(), url.to_owned());
        Ok(())
    }
}

type DriveResultMap = Arc<Mutex<HashMap<(String, String), Result<String, &'static str>>>>;

#[derive(Clone)]
struct FakeSource {
    results: DriveResultMap,
    calls: Arc<AtomicUsize>,
    requests: Arc<Mutex<Vec<DownloadUrlRequest>>>,
    delay: Duration,
}

impl FakeSource {
    fn new(default_result: Result<String, &'static str>) -> Self {
        Self {
            results: Arc::new(Mutex::new(HashMap::from([(
                ("pan123-main".to_owned(), "1".to_owned()),
                default_result,
            )]))),
            calls: Arc::new(AtomicUsize::new(0)),
            requests: Arc::new(Mutex::new(Vec::new())),
            delay: Duration::ZERO,
        }
    }

    fn with_results(
        results: impl IntoIterator<Item = ((String, String), Result<String, &'static str>)>,
    ) -> Self {
        Self {
            results: Arc::new(Mutex::new(results.into_iter().collect())),
            calls: Arc::new(AtomicUsize::new(0)),
            requests: Arc::new(Mutex::new(Vec::new())),
            delay: Duration::ZERO,
        }
    }

    fn with_delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl DownloadUrlSource for FakeSource {
    async fn get_download_url(&self, request: &DownloadUrlRequest) -> AppResult<String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.requests.lock().unwrap().push(request.clone());
        if !self.delay.is_zero() {
            tokio::time::sleep(self.delay).await;
        }

        let result = self
            .results
            .lock()
            .unwrap()
            .get(&(request.drive_id.clone(), request.remote_file_id.clone()))
            .cloned()
            .unwrap_or(Err("not_found"));

        match result {
            Ok(url) => Ok(url),
            Err("not_found") => Err(AppError::NotFound("missing".to_string())),
            Err("unauthorized") => Err(AppError::Unauthorized("unauthorized".to_string())),
            Err(kind) => Err(AppError::ExternalService(kind.to_string(), false)),
        }
    }
}

#[tokio::test]
async fn resolve_returns_cached_url() {
    let cache = FakeCache::with_download_url("pan123-main", "1", "https://cached");
    let source = FakeSource::new(Ok("https://remote".to_string()));
    let service = ResolveDownloadUrlService::new(cache, source.clone());

    let result = service.resolve("pan123-main", "1", None).await.unwrap();
    assert_eq!(result, "https://cached");
    assert_eq!(source.calls(), 0);
}

#[tokio::test]
async fn resolve_isolates_cache_by_drive_id_and_user_agent() {
    let source = FakeSource::with_results([
        (
            ("drive-a".to_owned(), "42".to_owned()),
            Ok("https://a/42".to_owned()),
        ),
        (
            ("drive-b".to_owned(), "42".to_owned()),
            Ok("https://b/42".to_owned()),
        ),
    ]);
    let service = ResolveDownloadUrlService::new(FakeCache::default(), source.clone());

    assert_eq!(
        service.resolve("drive-a", "42", None).await.unwrap(),
        "https://a/42"
    );
    assert_eq!(
        service.resolve("drive-b", "42", None).await.unwrap(),
        "https://b/42"
    );
    // Different UA misses cache and forwards UA to source
    assert_eq!(
        service
            .resolve("drive-a", "42", Some("CustomPlayer/1.0"))
            .await
            .unwrap(),
        "https://a/42"
    );
    // Same UA hits cache
    assert_eq!(
        service
            .resolve("drive-a", "42", Some("CustomPlayer/1.0"))
            .await
            .unwrap(),
        "https://a/42"
    );
    assert_eq!(source.calls(), 3);
    assert_eq!(
        source.requests.lock().unwrap()[2].user_agent.as_deref(),
        Some("CustomPlayer/1.0")
    );
}

#[tokio::test]
async fn resolve_maps_not_found_unauthorized_and_errors() {
    let service =
        ResolveDownloadUrlService::new(FakeCache::default(), FakeSource::new(Err("not_found")));
    assert!(matches!(
        service.resolve("pan123-main", "1", None).await.unwrap_err(),
        AppError::NotFound(_)
    ));

    let service =
        ResolveDownloadUrlService::new(FakeCache::default(), FakeSource::new(Err("unauthorized")));
    assert!(matches!(
        service.resolve("pan123-main", "1", None).await.unwrap_err(),
        AppError::Unauthorized(_)
    ));

    let service =
        ResolveDownloadUrlService::new(FakeCache::default(), FakeSource::new(Err("boom")));
    assert!(matches!(
        service.resolve("pan123-main", "1", None).await.unwrap_err(),
        AppError::ExternalService(_, _)
    ));

    let service =
        ResolveDownloadUrlService::new(FakeCache::default(), FakeSource::new(Ok(String::new())));
    assert!(matches!(
        service.resolve("pan123-main", "1", None).await.unwrap_err(),
        AppError::ExternalService(_, false)
    ));
}

#[tokio::test]
async fn resolve_coalesces_concurrent_cache_misses_for_same_file_id() {
    let source =
        FakeSource::new(Ok("https://remote".to_string())).with_delay(Duration::from_millis(50));
    let service = Arc::new(ResolveDownloadUrlService::new(
        FakeCache::default(),
        source.clone(),
    ));

    let mut handles = Vec::new();
    for _ in 0..8 {
        let service = service.clone();
        handles.push(tokio::spawn(async move {
            service.resolve("pan123-main", "1", None).await
        }));
    }

    let mut urls = Vec::new();
    for handle in handles {
        match handle.await.unwrap() {
            Ok(url) => urls.push(url),
            Err(other) => panic!("expected ok, got {other:?}"),
        }
    }

    assert_eq!(urls, vec!["https://remote".to_string(); 8]);
    assert_eq!(source.calls(), 1);
}

#[tokio::test]
async fn resolve_does_not_coalesce_different_drives_or_file_ids() {
    let source = FakeSource::with_results([
        (
            ("pan123-main".to_owned(), "1".to_owned()),
            Ok("https://remote/1".to_string()),
        ),
        (
            ("pan123-main".to_owned(), "2".to_owned()),
            Ok("https://remote/2".to_string()),
        ),
        (
            ("pan123-backup".to_owned(), "1".to_owned()),
            Ok("https://remote/backup-1".to_string()),
        ),
    ])
    .with_delay(Duration::from_millis(20));
    let service = Arc::new(ResolveDownloadUrlService::new(
        FakeCache::default(),
        source.clone(),
    ));

    let first = {
        let service = service.clone();
        tokio::spawn(async move { service.resolve("pan123-main", "1", None).await })
    };
    let second = {
        let service = service.clone();
        tokio::spawn(async move { service.resolve("pan123-main", "2", None).await })
    };
    let third = {
        let service = service.clone();
        tokio::spawn(async move { service.resolve("pan123-backup", "1", None).await })
    };

    assert_eq!(first.await.unwrap().unwrap(), "https://remote/1");
    assert_eq!(second.await.unwrap().unwrap(), "https://remote/2");
    assert_eq!(third.await.unwrap().unwrap(), "https://remote/backup-1");
    assert_eq!(source.calls(), 3);
}

#[tokio::test]
async fn resolve_cleans_inflight_after_failure_and_allows_retry() {
    let source = FakeSource::new(Err("boom")).with_delay(Duration::from_millis(50));
    let service = Arc::new(ResolveDownloadUrlService::new(
        FakeCache::default(),
        source.clone(),
    ));

    let first = {
        let service = service.clone();
        tokio::spawn(async move { service.resolve("pan123-main", "1", None).await })
    };
    let second = {
        let service = service.clone();
        tokio::spawn(async move { service.resolve("pan123-main", "1", None).await })
    };

    assert!(matches!(
        first.await.unwrap().unwrap_err(),
        AppError::ExternalService(_, _)
    ));
    assert!(matches!(
        second.await.unwrap().unwrap_err(),
        AppError::ExternalService(_, _)
    ));
    assert_eq!(source.calls(), 1);

    let retry = service.resolve("pan123-main", "1", None).await.unwrap_err();
    assert!(matches!(retry, AppError::ExternalService(_, _)));
    assert_eq!(source.calls(), 2);
}
