use std::sync::Arc;

use tracing::info;

use crate::{
    domain::{
        library::{
            build_legacy_strm_url, build_media_file_strm_url,
            path_mapping::SyncPathMapper,
            sync_plan::{LocalNode, PlannedFile, PlannedFileKind, SyncPlan, build_sync_plan},
        },
        media::{FileType, Metadata},
    },
    error::{AppError, AppResult},
};

use super::ports::{
    FileStore, FileStoreHandle, LibraryGateway, LibraryGatewayHandle, LibraryMediaUpdate,
    LibraryMediaUpdateKind, LibraryUpdateNotifierHandle, notify_library_updates,
};

#[derive(Debug, Clone)]
pub struct SyncStrmConfig {
    pub remote_path: String,
    pub local_path: String,
    pub strm_download_url: String,
}

#[derive(Clone)]
pub struct SyncStrmService {
    remote: LibraryGatewayHandle,
    file_store: FileStoreHandle,
    notifier: LibraryUpdateNotifierHandle,
    config: SyncStrmConfig,
}

impl SyncStrmService {
    pub fn new(
        remote: impl LibraryGateway + 'static,
        file_store: impl FileStore + 'static,
        config: SyncStrmConfig,
        notifier: LibraryUpdateNotifierHandle,
    ) -> Self {
        Self {
            remote: Arc::new(remote),
            file_store: Arc::new(file_store),
            notifier,
            config,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub created: u32,
    pub modified: u32,
    pub deleted: u32,
    pub unchanged: u32,
}

impl SyncReport {
    fn record_change(&mut self, kind: Option<LibraryMediaUpdateKind>) {
        match kind {
            Some(LibraryMediaUpdateKind::Created) => self.created += 1,
            Some(LibraryMediaUpdateKind::Modified) => self.modified += 1,
            Some(LibraryMediaUpdateKind::Deleted) => self.deleted += 1,
            None => self.unchanged += 1,
        }
    }
}

impl SyncStrmService {
    pub async fn execute(&self) -> AppResult<SyncReport> {
        let remote_path = self.config.remote_path.clone();
        let root_id = self
            .remote
            .get_library_dir_id_by_path(&remote_path)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("remote path not found: {remote_path}")))?;
        let mapper = SyncPathMapper::new(
            self.config.remote_path.clone(),
            self.config.local_path.clone(),
        );
        let remote_snapshot = self
            .collect_remote_snapshot(&mapper, &remote_path, root_id)
            .await?;
        let local_entries = self
            .collect_local_nodes(self.config.local_path.as_str())
            .await?;
        let plan = build_sync_plan(
            remote_snapshot.files,
            remote_snapshot.directories,
            local_entries,
        );

        self.execute_plan(plan).await
    }

    async fn collect_remote_snapshot(
        &self,
        mapper: &SyncPathMapper,
        path: &str,
        dir_id: String,
    ) -> AppResult<RemoteSnapshot> {
        let mut stack = vec![(path.to_string(), dir_id)];
        let mut planned_files = Vec::new();
        let mut directories = Vec::new();

        while let Some((current_path, current_dir_id)) = stack.pop() {
            directories.push(mapper.remote_to_local_path(current_path.as_str()));
            let files = self
                .remote
                .list_library_files(current_dir_id.as_str())
                .await?;
            for file in files {
                let file_path = format!("{current_path}/{}", file.file_name);
                let meta = Metadata::parse(&file.file_name);
                if file.is_dir {
                    stack.push((file_path, file.file_id));
                } else if meta.is_video() {
                    planned_files.push(PlannedFile {
                        local_path: mapper.remote_to_local_strm_path(&file_path, &meta.extension),
                        kind: PlannedFileKind::Strm {
                            remote_path: file_path,
                            file_id: file.file_id,
                        },
                    });
                } else if meta.file_type == FileType::Subtitle {
                    planned_files.push(PlannedFile {
                        local_path: mapper.remote_to_local_path(&file_path),
                        kind: PlannedFileKind::Subtitle {
                            file_id: file.file_id,
                            remote_size: file.size,
                        },
                    });
                }
            }
        }

        Ok(RemoteSnapshot {
            files: planned_files,
            directories,
        })
    }

    async fn collect_local_nodes(&self, root_dir: &str) -> AppResult<Vec<LocalNode>> {
        let mut stack = vec![root_dir.to_string()];
        let mut nodes = Vec::new();

        while let Some(current_dir) = stack.pop() {
            for entry in self.file_store.read_dir(current_dir.as_str()).await? {
                if entry.is_dir {
                    stack.push(entry.path.clone());
                }
                nodes.push(LocalNode {
                    path: entry.path,
                    is_dir: entry.is_dir,
                });
            }
        }

        Ok(nodes)
    }

    async fn execute_plan(&self, plan: SyncPlan) -> AppResult<SyncReport> {
        let mut updates = Vec::new();
        let mut report = SyncReport::default();
        let result = self.apply_plan(plan, &mut updates, &mut report).await;
        notify_library_updates(self.notifier.as_ref(), &updates).await;
        result?;
        Ok(report)
    }

    async fn apply_plan(
        &self,
        plan: SyncPlan,
        updates: &mut Vec<LibraryMediaUpdate>,
        report: &mut SyncReport,
    ) -> AppResult<()> {
        for file in plan.files {
            let kind = match file.kind {
                PlannedFileKind::Strm {
                    remote_path,
                    file_id,
                } => {
                    self.sync_strm_file(&remote_path, file_id.as_str(), file.local_path.as_str())
                        .await?
                }
                PlannedFileKind::Subtitle {
                    file_id,
                    remote_size,
                } => {
                    self.sync_subtitle_file(file_id.as_str(), remote_size, file.local_path.as_str())
                        .await?
                }
            };
            report.record_change(kind);
            if let Some(kind) = kind {
                updates.push(LibraryMediaUpdate {
                    path: file.local_path,
                    kind,
                });
            }
        }

        for stale_file in plan.stale_files {
            self.file_store.remove_file(stale_file.as_str()).await?;
            info!("Deleted stale local file: {stale_file}");
            report.deleted += 1;
            updates.push(LibraryMediaUpdate {
                path: stale_file,
                kind: LibraryMediaUpdateKind::Deleted,
            });
        }

        for stale_dir in plan.stale_dirs {
            self.file_store.remove_dir_all(stale_dir.as_str()).await?;
            info!("Deleted stale local directory: {stale_dir}");
            report.deleted += 1;
            updates.push(LibraryMediaUpdate {
                path: stale_dir,
                kind: LibraryMediaUpdateKind::Deleted,
            });
        }

        Ok(())
    }

    // Interim ADR-0006 (#217): consumed by #218 DB-first Sync `.strm` generation.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn build_media_file_strm_url(
        &self,
        logical_rel_path: &str,
        library_file_id: i64,
    ) -> String {
        build_media_file_strm_url(
            &self.config.strm_download_url,
            logical_rel_path,
            library_file_id,
        )
    }

    async fn sync_strm_file(
        &self,
        remote_file_path: &str,
        file_id: &str,
        local_path: &str,
    ) -> AppResult<Option<LibraryMediaUpdateKind>> {
        let expected_url =
            build_legacy_strm_url(&self.config.strm_download_url, remote_file_path, file_id);

        if let Some(existing) = self.file_store.read_to_string_if_exists(local_path).await? {
            if existing == expected_url {
                return Ok(None);
            }
            self.file_store
                .write(local_path, expected_url.as_bytes())
                .await?;
            info!("Strm file updated: {local_path}");
            return Ok(Some(LibraryMediaUpdateKind::Modified));
        }

        self.file_store.ensure_parent_dir(local_path).await?;
        self.file_store
            .write(local_path, expected_url.as_bytes())
            .await?;
        info!("Strm file created: {local_path}");
        Ok(Some(LibraryMediaUpdateKind::Created))
    }

    async fn sync_subtitle_file(
        &self,
        file_id: &str,
        remote_size: u64,
        local_path: &str,
    ) -> AppResult<Option<LibraryMediaUpdateKind>> {
        if let Some(size) = self.file_store.metadata_len_if_exists(local_path).await? {
            if size == remote_size {
                return Ok(None);
            }
            self.remote
                .download_library_file(file_id, local_path)
                .await?;
            info!("Subtitle file updated: {local_path}");
            return Ok(Some(LibraryMediaUpdateKind::Modified));
        }

        self.file_store.ensure_parent_dir(local_path).await?;
        self.remote
            .download_library_file(file_id, local_path)
            .await?;
        info!("Subtitle file created: {local_path}");
        Ok(Some(LibraryMediaUpdateKind::Created))
    }
}

struct RemoteSnapshot {
    files: Vec<PlannedFile>,
    directories: Vec<String>,
}

#[cfg(test)]
#[path = "sync_strm_tests.rs"]
mod tests;
