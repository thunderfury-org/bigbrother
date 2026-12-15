use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};
use tracing::{error, info};

use crate::{
    application::sync_strm::{SyncReport, SyncStrmService},
    error::AppError,
};

#[derive(Debug, Clone)]
pub(crate) enum LibrarySyncState {
    Idle,
    Running {
        started_at: DateTime<Utc>,
    },
    Succeeded {
        started_at: DateTime<Utc>,
        finished_at: DateTime<Utc>,
        report: SyncReport,
    },
    Failed {
        started_at: DateTime<Utc>,
        finished_at: DateTime<Utc>,
        error: AppError,
    },
}

#[derive(Debug, Clone)]
pub(crate) enum StartSync {
    Started(LibrarySyncState),
    AlreadyRunning(LibrarySyncState),
}

#[derive(Clone)]
pub(crate) struct LibrarySyncController {
    service_factory: Arc<dyn Fn() -> SyncStrmService + Send + Sync>,
    state: Arc<Mutex<LibrarySyncState>>,
}

impl LibrarySyncController {
    #[cfg(test)]
    pub(crate) fn new(service: SyncStrmService) -> Self {
        Self::from_factory(move || service.clone())
    }

    pub(crate) fn from_factory<F>(factory: F) -> Self
    where
        F: Fn() -> SyncStrmService + Send + Sync + 'static,
    {
        Self {
            service_factory: Arc::new(factory),
            state: Arc::new(Mutex::new(LibrarySyncState::Idle)),
        }
    }

    pub(crate) fn snapshot(&self) -> LibrarySyncState {
        self.state
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone()
    }

    pub(crate) fn try_start(&self) -> StartSync {
        let started_at = Utc::now();
        let running = LibrarySyncState::Running { started_at };
        {
            let mut state = self.state.lock().unwrap_or_else(|err| err.into_inner());
            if matches!(*state, LibrarySyncState::Running { .. }) {
                return StartSync::AlreadyRunning(state.clone());
            }
            *state = running.clone();
        }

        let service = (self.service_factory)();
        let state = self.state.clone();
        tokio::spawn(async move {
            info!("Starting library strm sync");
            let result = service.execute().await;
            let finished_at = Utc::now();
            let mut guard = state.lock().unwrap_or_else(|err| err.into_inner());
            *guard = match result {
                Ok(report) => {
                    info!(
                        created = report.created,
                        modified = report.modified,
                        deleted = report.deleted,
                        unchanged = report.unchanged,
                        "Library strm sync completed"
                    );
                    LibrarySyncState::Succeeded {
                        started_at,
                        finished_at,
                        report,
                    }
                }
                Err(error) => {
                    error!(error = %error, "Library strm sync failed");
                    LibrarySyncState::Failed {
                        started_at,
                        finished_at,
                        error,
                    }
                }
            };
        });
        StartSync::Started(running)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use tokio::sync::Notify;

    use super::*;
    use crate::{
        application::{
            ports::{
                FileStore, LibraryGateway, LibraryMediaUpdate, LibraryUpdateNotifier, LocalEntry,
                MediaDirectoryRecord,
            },
            sync_strm::SyncStrmConfig,
        },
        domain::{import::LibraryFile, share::FileHash},
        error::AppResult,
    };

    #[derive(Clone, Default)]
    struct StubRemote {
        dirs: Arc<HashMap<String, Vec<LibraryFile>>>,
        root_ids: Arc<HashMap<String, String>>,
        gate_root: Option<(String, Arc<Notify>, Arc<tokio::sync::Mutex<()>>)>,
    }

    #[async_trait::async_trait]
    impl LibraryGateway for StubRemote {
        async fn list_library_files(&self, dir_id: &str) -> AppResult<Vec<LibraryFile>> {
            if let Some((gated_path, entered, gate)) = &self.gate_root
                && self.root_ids.get(gated_path).map(String::as_str) == Some(dir_id)
            {
                entered.notify_one();
                let _guard = gate.lock().await;
            }
            Ok(self.dirs.get(dir_id).cloned().unwrap_or_default())
        }

        async fn get_library_dir_id_by_path(&self, path: &str) -> AppResult<Option<String>> {
            Ok(self.root_ids.get(path).cloned())
        }

        async fn ensure_dir(&self, _path: &str) -> AppResult<String> {
            unimplemented!()
        }

        async fn list_library_dir_ids(&self, _dir_id: &str) -> AppResult<HashMap<String, String>> {
            unimplemented!()
        }

        async fn mkdir_library_dir(
            &self,
            _parent_dir_id: &str,
            _folder_name: &str,
        ) -> AppResult<String> {
            unimplemented!()
        }

        async fn trash_library_files(&self, _file_ids: &[String]) -> AppResult<()> {
            unimplemented!()
        }

        async fn upload(
            &self,
            _parent_dir_id: &str,
            _file_name: &str,
            _hash: &FileHash,
            _size: u64,
        ) -> AppResult<Option<String>> {
            unimplemented!()
        }

        async fn download_library_file(&self, _file_id: &str, _local_path: &str) -> AppResult<()> {
            Ok(())
        }

        async fn search_media_dirs(&self, _keyword: &str) -> AppResult<Vec<MediaDirectoryRecord>> {
            unimplemented!()
        }
    }

    #[derive(Clone, Default)]
    struct RecordingFileStore {
        writes: Arc<Mutex<Vec<(String, String)>>>,
    }

    #[async_trait::async_trait]
    impl FileStore for RecordingFileStore {
        async fn read_to_string_if_exists(&self, _path: &str) -> AppResult<Option<String>> {
            Ok(None)
        }
        async fn metadata_len_if_exists(&self, _path: &str) -> AppResult<Option<u64>> {
            Ok(None)
        }
        async fn ensure_parent_dir(&self, _path: &str) -> AppResult<()> {
            Ok(())
        }
        async fn write(&self, path: &str, content: &[u8]) -> AppResult<()> {
            self.writes.lock().unwrap().push((
                path.to_owned(),
                String::from_utf8_lossy(content).into_owned(),
            ));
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

    #[derive(Clone, Default)]
    struct RecordingNotifier {
        batches: Arc<Mutex<Vec<Vec<LibraryMediaUpdate>>>>,
    }

    #[async_trait::async_trait]
    impl LibraryUpdateNotifier for RecordingNotifier {
        async fn notify(&self, updates: &[LibraryMediaUpdate]) -> AppResult<()> {
            self.batches.lock().unwrap().push(updates.to_vec());
            Ok(())
        }
    }

    #[tokio::test]
    async fn from_factory_isolates_inflight_sync_from_subsequent_factory_updates() {
        let entered = Arc::new(Notify::new());
        let gate = Arc::new(tokio::sync::Mutex::new(()));
        let hold = gate.lock().await;

        let mut root_ids = HashMap::new();
        root_ids.insert("/v1".to_owned(), "1".to_owned());
        root_ids.insert("/v2".to_owned(), "2".to_owned());
        let mut dirs = HashMap::new();
        dirs.insert(
            "1".to_owned(),
            vec![LibraryFile {
                file_id: "101".to_owned(),
                file_name: "Movie.2024.mkv".to_owned(),
                is_dir: false,
                size: 100,
                hash: String::new(),
            }],
        );
        dirs.insert(
            "2".to_owned(),
            vec![LibraryFile {
                file_id: "202".to_owned(),
                file_name: "Show.2025.mkv".to_owned(),
                is_dir: false,
                size: 200,
                hash: String::new(),
            }],
        );

        let remote = StubRemote {
            dirs: Arc::new(dirs),
            root_ids: Arc::new(root_ids),
            gate_root: Some(("/v1".to_owned(), entered.clone(), gate.clone())),
        };
        let store = RecordingFileStore::default();
        let notifier_v1 = Arc::new(RecordingNotifier::default());
        let notifier_v2 = Arc::new(RecordingNotifier::default());

        let current_cfg = Arc::new(Mutex::new((
            SyncStrmConfig {
                remote_path: "/v1".to_owned(),
                local_path: "/local_v1".to_owned(),
                strm_download_url: "http://host/d".to_owned(),
            },
            notifier_v1.clone() as Arc<dyn LibraryUpdateNotifier>,
        )));

        let controller = LibrarySyncController::from_factory({
            let current_cfg = current_cfg.clone();
            let remote = remote.clone();
            let store = store.clone();
            move || {
                let (cfg, notifier) = current_cfg.lock().unwrap().clone();
                SyncStrmService::new(remote.clone(), store.clone(), cfg, notifier)
            }
        });

        assert!(matches!(controller.try_start(), StartSync::Started(_)));
        entered.notified().await;

        // Swap factory config while sync v1 is in-flight
        *current_cfg.lock().unwrap() = (
            SyncStrmConfig {
                remote_path: "/v2".to_owned(),
                local_path: "/local_v2".to_owned(),
                strm_download_url: "http://host/d".to_owned(),
            },
            notifier_v2.clone() as Arc<dyn LibraryUpdateNotifier>,
        );

        drop(hold);
        while matches!(controller.snapshot(), LibrarySyncState::Running { .. }) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(matches!(
            controller.snapshot(),
            LibrarySyncState::Succeeded { .. }
        ));
        assert_eq!(store.writes.lock().unwrap().len(), 1);
        assert_eq!(
            store.writes.lock().unwrap()[0].0,
            "/local_v1/Movie.2024.strm"
        );
        assert_eq!(notifier_v1.batches.lock().unwrap().len(), 1);
        assert!(notifier_v2.batches.lock().unwrap().is_empty());

        // Next sync uses v2 snapshot
        assert!(matches!(controller.try_start(), StartSync::Started(_)));
        while matches!(controller.snapshot(), LibrarySyncState::Running { .. }) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(store.writes.lock().unwrap().len(), 2);
        assert_eq!(
            store.writes.lock().unwrap()[1].0,
            "/local_v2/Show.2025.strm"
        );
        assert_eq!(notifier_v2.batches.lock().unwrap().len(), 1);
    }
}
