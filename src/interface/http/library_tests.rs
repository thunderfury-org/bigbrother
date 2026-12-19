use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use axum::{Router, body::to_bytes, http::StatusCode};
use serde_json::Value;
use tower::ServiceExt;

use crate::{
    application::{
        file_index::FileIndexService,
        library_locks::LibraryLockCoordinator,
        ports::{
            DriveRegistry, DriveRegistryHandle, FileStore, LibraryGateway, LocalEntry,
            MediaLibraryRepo, RegisteredDrive,
        },
        sync_strm::{SyncStrmConfig, SyncStrmService},
    },
    domain::{drive::DriveProviderKind, import::LibraryFile, share::FileHash},
    error::AppResult,
    infrastructure::repo::{
        file_index::SeaOrmFileIndexRepository, import_record::SeaOrmImportRecordRepository,
        media_library::SeaOrmMediaLibraryRepository,
    },
    interface::{
        http::console::{ConsoleContext, new_router},
        library_sync::LibrarySyncController,
    },
    migration::{Migrator, MigratorTrait},
};

#[derive(Clone, Default)]
struct FakeRemote {
    root_ids: Arc<Mutex<HashMap<String, String>>>,
    dirs: Arc<Mutex<HashMap<String, Vec<LibraryFile>>>>,
    list_hold: Option<Arc<tokio::sync::Mutex<()>>>,
}

#[async_trait::async_trait]
impl LibraryGateway for FakeRemote {
    async fn list_library_files(&self, dir_id: &str) -> AppResult<Vec<LibraryFile>> {
        if let Some(hold) = &self.list_hold {
            let _guard = hold.lock().await;
        }
        Ok(self
            .dirs
            .lock()
            .unwrap()
            .get(dir_id)
            .cloned()
            .unwrap_or_default())
    }

    async fn get_library_dir_id_by_path(&self, path: &str) -> AppResult<Option<String>> {
        Ok(self.root_ids.lock().unwrap().get(path).cloned())
    }

    async fn ensure_dir(&self, _path: &str) -> AppResult<String> {
        unimplemented!()
    }
    async fn trash_library_files(&self, _file_ids: &[String]) -> AppResult<()> {
        unimplemented!()
    }
    async fn upload(
        &self,
        _p: &str,
        _n: &str,
        _h: &FileHash,
        _s: u64,
    ) -> AppResult<Option<String>> {
        unimplemented!()
    }
    async fn download_library_file(&self, _file_id: &str, _local_path: &str) -> AppResult<()> {
        Ok(())
    }
}

#[derive(Clone, Default)]
struct FakeDriveRegistry {
    drives: Arc<Mutex<Vec<RegisteredDrive>>>,
}

impl DriveRegistry for FakeDriveRegistry {
    fn list_enabled_drives(&self) -> Vec<RegisteredDrive> {
        self.drives.lock().unwrap().clone()
    }

    fn get_drive(&self, drive_id: &str) -> Option<RegisteredDrive> {
        self.drives
            .lock()
            .unwrap()
            .iter()
            .find(|d| d.drive_id == drive_id)
            .cloned()
    }
}

#[derive(Clone, Default)]
struct FakeFileStore;

#[async_trait::async_trait]
impl FileStore for FakeFileStore {
    async fn read_to_string_if_exists(&self, _path: &str) -> AppResult<Option<String>> {
        Ok(None)
    }
    async fn metadata_len_if_exists(&self, _path: &str) -> AppResult<Option<u64>> {
        Ok(None)
    }
    async fn ensure_parent_dir(&self, _path: &str) -> AppResult<()> {
        Ok(())
    }
    async fn write(&self, _path: &str, _content: &[u8]) -> AppResult<()> {
        Ok(())
    }
    async fn read_dir(&self, _path: &str) -> AppResult<Vec<LocalEntry>> {
        Ok(Vec::new())
    }
    async fn remove_file(&self, _path: &str) -> AppResult<()> {
        Ok(())
    }
    async fn remove_dir_all(&self, _path: &str) -> AppResult<()> {
        Ok(())
    }
    async fn remove_file_if_exists(&self, _path: &str) -> AppResult<()> {
        Ok(())
    }
    async fn remove_dir_all_if_exists(&self, _path: &str) -> AppResult<()> {
        Ok(())
    }
}

async fn fresh_db() -> sea_orm::DatabaseConnection {
    let mut options = sea_orm::ConnectOptions::new("sqlite::memory:");
    options.sqlx_logging(false);
    let db = sea_orm::Database::connect(options).await.unwrap();
    Migrator::up(&db, None).await.unwrap();
    db
}

async fn router_without_sync() -> Router {
    let db = fresh_db().await;
    let repo = SeaOrmImportRecordRepository::new(db.clone());
    let files = FileIndexService::new(SeaOrmFileIndexRepository::new(db));
    new_router(ConsoleContext::new_without_import(repo, files))
}

async fn router_with_drives_and_db(
    db: sea_orm::DatabaseConnection,
    drives: Vec<RegisteredDrive>,
) -> (Router, SyncStrmService) {
    let repo = SeaOrmImportRecordRepository::new(db.clone());
    let files = FileIndexService::new(SeaOrmFileIndexRepository::new(db.clone()));
    let media_library: MediaLibraryRepo = Arc::new(SeaOrmMediaLibraryRepository::new(db));
    let registry: DriveRegistryHandle = Arc::new(FakeDriveRegistry {
        drives: Arc::new(Mutex::new(drives)),
    });
    let service = SyncStrmService::new(
        registry.clone(),
        media_library.clone(),
        LibraryLockCoordinator::new(),
        Arc::new(FakeFileStore),
        Arc::new(crate::application::ports::NoopLibraryUpdateNotifier),
        SyncStrmConfig {
            local_path: "/local".into(),
            strm_download_url: "https://host/d".into(),
        },
    );
    let controller = LibrarySyncController::new(service.clone());
    let router = new_router(ConsoleContext::new_with_library_sync(
        repo,
        files,
        controller,
        media_library,
        registry,
    ));
    (router, service)
}

async fn router_with_drives(drives: Vec<RegisteredDrive>) -> Router {
    let db = fresh_db().await;
    router_with_drives_and_db(db, drives).await.0
}

async fn router_with_sync(remote: FakeRemote) -> Router {
    router_with_drives(vec![RegisteredDrive {
        drive_id: "pan123-main".into(),
        name: "主盘".into(),
        provider: DriveProviderKind::Pan123,
        priority: 100,
        remote_path: "/remote".into(),
        capabilities: DriveProviderKind::Pan123.capabilities(),
        gateway: Arc::new(remote),
    }])
    .await
}

fn movie_remote_with(file_id: &str, size: u64) -> FakeRemote {
    let remote = FakeRemote::default();
    remote
        .root_ids
        .lock()
        .unwrap()
        .insert("/remote".into(), "1".into());
    remote.dirs.lock().unwrap().insert(
        "1".into(),
        vec![LibraryFile {
            file_id: "2".into(),
            file_name: "Inception (2010) {tmdb-27205}".into(),
            is_dir: true,
            size: 0,
            hash: String::new(),
            provider_meta_json: None,
        }],
    );
    remote.dirs.lock().unwrap().insert(
        "2".into(),
        vec![LibraryFile {
            file_id: file_id.into(),
            file_name: "Movie.2024.1080p.WEB-DL.mkv".into(),
            is_dir: false,
            size,
            hash: String::new(),
            provider_meta_json: None,
        }],
    );
    remote
}

fn movie_remote() -> FakeRemote {
    movie_remote_with("3", 100)
}

fn request(method: &str, uri: &str) -> axum::http::Request<axum::body::Body> {
    axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .body(axum::body::Body::empty())
        .unwrap()
}

fn json_request(method: &str, uri: &str, body: Value) -> axum::http::Request<axum::body::Body> {
    axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(axum::body::Body::from(body.to_string()))
        .unwrap()
}

async fn json_body(response: axum::http::Response<axum::body::Body>) -> Value {
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

async fn wait_until_not_running(router: &Router) -> Value {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        let response = router
            .clone()
            .oneshot(request("GET", "/api/library/sync"))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = json_body(response).await;
        if body["status"] != "running" {
            return body;
        }
        if std::time::Instant::now() > deadline {
            panic!("timed out waiting for library sync");
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn library_sync_returns_503_without_service() {
    let router = router_without_sync().await;
    for method in ["GET", "POST"] {
        let response = router
            .clone()
            .oneshot(request(method, "/api/library/sync"))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert_eq!(bytes.as_ref(), b"library sync service not available");
    }
}

#[tokio::test]
async fn get_library_sync_returns_idle() {
    let router = router_with_sync(movie_remote()).await;
    let response = router
        .oneshot(request("GET", "/api/library/sync"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["status"], "idle");
    assert!(body["started_at"].is_null());
    assert_eq!(body["created"], 0);
    assert_eq!(body["conflict_count"], 0);
    assert_eq!(body["shadowed_count"], 0);
    assert_eq!(body["orphan_count"], 0);
    assert_eq!(body["conflicts"], serde_json::json!([]));
    assert_eq!(body["drives"].as_array().unwrap().len(), 1);
    assert_eq!(body["drives"][0]["drive_id"], "pan123-main");
    assert_eq!(body["drives"][0]["status"], "idle");
}

#[tokio::test]
async fn post_library_sync_starts_and_completes() {
    let router = router_with_sync(movie_remote()).await;
    let response = router
        .clone()
        .oneshot(request("POST", "/api/library/sync"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let body = json_body(response).await;
    assert_eq!(body["status"], "running");
    assert!(body["finished_at"].is_null());

    let body = wait_until_not_running(&router).await;
    assert_eq!(body["status"], "succeeded");
    assert_eq!(body["created"], 1);
    assert!(body["target_drive_id"].is_null());
    assert_eq!(body["drives"].as_array().unwrap().len(), 1);
    assert_eq!(body["drives"][0]["drive_id"], "pan123-main");
    assert_eq!(body["drives"][0]["status"], "succeeded");
    assert_eq!(body["drives"][0]["scanned_files"], 1);
    assert_eq!(body["drives"][0]["scanned_dirs"], 2);
    assert_eq!(body["drives"][0]["strm_created"], 1);
    assert!(body["started_at"].is_string());
    assert!(body["finished_at"].is_string());
}

#[tokio::test]
async fn post_library_sync_supports_targeted_drive_and_reports_conflicts() {
    let router = router_with_drives(vec![
        RegisteredDrive {
            drive_id: "pan123-main".into(),
            name: "主盘".into(),
            provider: DriveProviderKind::Pan123,
            priority: 100,
            remote_path: "/remote".into(),
            capabilities: DriveProviderKind::Pan123.capabilities(),
            gateway: Arc::new(movie_remote_with("3", 100)),
        },
        RegisteredDrive {
            drive_id: "pan123-backup".into(),
            name: "备份盘".into(),
            provider: DriveProviderKind::Pan123,
            priority: 50,
            remote_path: "/remote".into(),
            capabilities: DriveProviderKind::Pan123.capabilities(),
            gateway: Arc::new(movie_remote_with("4", 500)),
        },
    ])
    .await;

    // 1. Targeted sync of pan123-main only keeps pan123-backup visible in idle state
    let resp = router
        .clone()
        .oneshot(json_request(
            "POST",
            "/api/library/sync",
            serde_json::json!({ "drive_id": "pan123-main" }),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::ACCEPTED);
    let targeted = wait_until_not_running(&router).await;
    assert_eq!(targeted["status"], "succeeded");
    assert_eq!(targeted["target_drive_id"], "pan123-main");
    assert_eq!(targeted["drives"].as_array().unwrap().len(), 2);
    assert_eq!(targeted["drives"][0]["drive_id"], "pan123-main");
    assert_eq!(targeted["drives"][0]["status"], "succeeded");
    assert_eq!(targeted["drives"][1]["drive_id"], "pan123-backup");
    assert_eq!(targeted["drives"][1]["status"], "idle");
    assert_eq!(targeted["conflict_count"], 0);

    // 2. Full sync triggers conflict summary across drives
    let resp2 = router
        .clone()
        .oneshot(request("POST", "/api/library/sync"))
        .await
        .unwrap();
    assert_eq!(resp2.status(), StatusCode::ACCEPTED);
    let all = wait_until_not_running(&router).await;
    assert_eq!(all["status"], "succeeded");
    assert_eq!(all["conflict_count"], 1);
    assert_eq!(all["shadowed_count"], 1);
    assert_eq!(all["conflicts"][0]["winner_drive_id"], "pan123-backup");
    assert_eq!(all["conflicts"][0]["tmdb_id"], 27205);
    assert_eq!(all["drives"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn running_library_sync_reports_conflict_groups_not_shadowed_files() {
    let drive =
        |drive_id: &str, name: &str, priority: i32, file_id: &str, size: u64| RegisteredDrive {
            drive_id: drive_id.into(),
            name: name.into(),
            provider: DriveProviderKind::Pan123,
            priority,
            remote_path: "/remote".into(),
            capabilities: DriveProviderKind::Pan123.capabilities(),
            gateway: Arc::new(movie_remote_with(file_id, size)),
        };
    let router = router_with_drives(vec![
        drive("pan123-main", "主盘", 100, "3", 100),
        drive("pan123-backup", "备份盘", 50, "4", 500),
        drive("pan123-archive", "归档盘", 40, "5", 300),
    ])
    .await;

    let resp = router
        .clone()
        .oneshot(request("POST", "/api/library/sync"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::ACCEPTED);
    let settled = wait_until_not_running(&router).await;
    assert_eq!(settled["status"], "succeeded");
    // One slot with two losing files: one conflict group, two shadowed files.
    assert_eq!(settled["conflict_count"], 1);
    assert_eq!(settled["shadowed_count"], 2);
    assert_eq!(settled["conflicts"].as_array().unwrap().len(), 1);
    assert_eq!(
        settled["conflicts"][0]["candidates"]
            .as_array()
            .unwrap()
            .len(),
        3
    );

    // The running response omits the conflict list but must keep the same unit.
    let resp = router
        .clone()
        .oneshot(request("POST", "/api/library/sync"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::ACCEPTED);
    let running = json_body(resp).await;
    assert_eq!(running["status"], "running");
    assert_eq!(running["conflict_count"], 1);
    assert_eq!(running["shadowed_count"], 2);
    assert!(running["conflicts"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn get_library_sync_persists_across_restart_and_reflects_cli_sync() {
    let db = fresh_db().await;
    let drives = vec![
        RegisteredDrive {
            drive_id: "pan123-main".into(),
            name: "主盘".into(),
            provider: DriveProviderKind::Pan123,
            priority: 100,
            remote_path: "/remote".into(),
            capabilities: DriveProviderKind::Pan123.capabilities(),
            gateway: Arc::new(movie_remote_with("3", 100)),
        },
        RegisteredDrive {
            drive_id: "pan123-backup".into(),
            name: "备份盘".into(),
            provider: DriveProviderKind::Pan123,
            priority: 50,
            remote_path: "/remote".into(),
            capabilities: DriveProviderKind::Pan123.capabilities(),
            gateway: Arc::new(movie_remote_with("4", 500)),
        },
    ];

    // Simulate CLI `bigbrother sync` writing directly to shared SQLite DB while Web server wasn't running
    let (_, cli_service) = router_with_drives_and_db(db.clone(), drives.clone()).await;
    cli_service
        .execute_target(crate::application::sync_strm::SyncTarget::AllEnabled)
        .await
        .unwrap();

    // Fresh ConsoleContext + fresh LibrarySyncController (simulating server restart) reads persisted sync & live conflicts
    let (restarted_router, _) = router_with_drives_and_db(db.clone(), drives).await;
    let resp = restarted_router
        .oneshot(request("GET", "/api/library/sync"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = json_body(resp).await;
    assert_eq!(body["status"], "succeeded");
    assert_eq!(body["created"], 1);
    assert_eq!(body["conflict_count"], 1);
    assert_eq!(body["shadowed_count"], 1);
    assert_eq!(body["orphan_count"], 0);
    assert_eq!(body["drives"].as_array().unwrap().len(), 2);
    assert_eq!(body["drives"][0]["status"], "succeeded");
    assert_eq!(body["drives"][1]["status"], "succeeded");
    assert!(body["finished_at"].is_string());
}

#[tokio::test]
async fn post_library_sync_rejects_invalid_json_with_400() {
    let router = router_with_sync(movie_remote()).await;
    let resp = router
        .oneshot(
            axum::http::Request::builder()
                .method("POST")
                .uri("/api/library/sync")
                .header("content-type", "application/json")
                .body(axum::body::Body::from("{invalid"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn post_library_sync_returns_409_when_running() {
    let hold = Arc::new(tokio::sync::Mutex::new(()));
    let _permit = hold.lock().await;
    let mut remote = movie_remote();
    remote.list_hold = Some(hold.clone());
    let router = router_with_sync(remote).await;

    let first = router
        .clone()
        .oneshot(request("POST", "/api/library/sync"))
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::ACCEPTED);

    let second = router
        .clone()
        .oneshot(request("POST", "/api/library/sync"))
        .await
        .unwrap();
    assert_eq!(second.status(), StatusCode::CONFLICT);
    let body = json_body(second).await;
    assert_eq!(body["status"], "running");
}

#[tokio::test]
async fn post_library_sync_failure_allows_retry() {
    let remote = FakeRemote::default();
    let router = router_with_sync(remote.clone()).await;

    let response = router
        .clone()
        .oneshot(request("POST", "/api/library/sync"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);

    let body = wait_until_not_running(&router).await;
    assert_eq!(body["status"], "failed");
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains("remote path not found")
    );

    remote
        .root_ids
        .lock()
        .unwrap()
        .insert("/remote".into(), "1".into());
    remote.dirs.lock().unwrap().insert(
        "1".into(),
        vec![LibraryFile {
            file_id: "2".into(),
            file_name: "Inception (2010) {tmdb-27205}".into(),
            is_dir: true,
            size: 0,
            hash: String::new(),
            provider_meta_json: None,
        }],
    );
    remote.dirs.lock().unwrap().insert(
        "2".into(),
        vec![LibraryFile {
            file_id: "3".into(),
            file_name: "Movie.2024.1080p.WEB-DL.mkv".into(),
            is_dir: false,
            size: 100,
            hash: String::new(),
            provider_meta_json: None,
        }],
    );

    let response = router
        .clone()
        .oneshot(request("POST", "/api/library/sync"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let body = wait_until_not_running(&router).await;
    assert_eq!(body["status"], "succeeded");
    assert_eq!(body["created"], 1);
}
