use std::collections::{BTreeMap, BTreeSet};

use tracing::warn;

use crate::{
    application::{
        library_locks::LibraryLockCoordinator,
        ports::{
            DriveRegistryHandle, FileStoreHandle, LibraryMediaUpdate, LibraryMediaUpdateKind,
            LibraryUpdateNotifierHandle, MediaItemSummary, MediaItemTree, MediaLibraryRepo,
            RegisteredDrive, notify_library_updates,
        },
    },
    domain::{
        drive::DriveProviderKind,
        library::{LibraryFileRole, path_mapping::normalize_remote_path},
        media::MediaType,
    },
    error::{AppError, AppResult},
};

const DEFAULT_SEARCH_LIMIT: u64 = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaDriveBadge {
    pub drive_id: String,
    pub drive_name: String,
    pub provider: Option<DriveProviderKind>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaDeleteCandidate {
    pub media_item_id: i64,
    pub media_type: MediaType,
    pub tmdb_id: u32,
    pub title: String,
    pub year: Option<String>,
    pub relative_path: String,
    pub display_name: String,
    pub library_file_count: u64,
    pub drive_ids: Vec<String>,
    pub drives: Vec<MediaDriveBadge>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaDirEntry {
    pub dir_id: String,
    pub display_name: String,
    pub deletable: bool,
    pub relative_path: Option<String>,
    pub media_item_id: Option<i64>,
    pub media_type: Option<MediaType>,
    pub tmdb_id: Option<u32>,
    pub title: Option<String>,
    pub year: Option<String>,
    pub library_file_count: Option<u64>,
    pub drive_ids: Vec<String>,
    pub drives: Vec<MediaDriveBadge>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteMediaTarget {
    MediaItemId {
        media_item_id: i64,
        expected_relative_path: Option<String>,
    },
    Tmdb {
        media_type: MediaType,
        tmdb_id: u32,
    },
    RelativePath {
        relative_path: String,
    },
}

#[derive(Clone)]
pub struct DeleteMediaService {
    repo: MediaLibraryRepo,
    drives: DriveRegistryHandle,
    locks: LibraryLockCoordinator,
    file_store: FileStoreHandle,
    local_path: String,
    notifier: LibraryUpdateNotifierHandle,
}

impl DeleteMediaService {
    pub fn new(
        repo: MediaLibraryRepo,
        drives: DriveRegistryHandle,
        locks: LibraryLockCoordinator,
        file_store: FileStoreHandle,
        local_path: impl Into<String>,
        notifier: LibraryUpdateNotifierHandle,
    ) -> Self {
        Self {
            repo,
            drives,
            locks,
            file_store,
            local_path: local_path.into(),
            notifier,
        }
    }

    pub async fn search_candidates(&self, keyword: &str) -> AppResult<Vec<MediaDeleteCandidate>> {
        let keyword = keyword.trim();
        if keyword.is_empty() {
            return Err(AppError::InvalidParameter("keyword is empty".to_owned()));
        }

        let summaries = self
            .repo
            .search_media_items(keyword, DEFAULT_SEARCH_LIMIT)
            .await?;
        Ok(summaries
            .into_iter()
            .map(|summary| self.summary_to_candidate(summary))
            .collect())
    }

    pub async fn get_candidate_by_id(
        &self,
        media_item_id: i64,
    ) -> AppResult<Option<MediaDeleteCandidate>> {
        if media_item_id <= 0 {
            return Err(AppError::InvalidParameter(
                "media_item_id must be positive".to_owned(),
            ));
        }
        let Some(tree) = self.repo.get_media_item_tree_by_id(media_item_id).await? else {
            return Ok(None);
        };
        Ok(Some(self.tree_to_candidate(&tree)))
    }

    pub async fn list_children(&self, parent_path: Option<&str>) -> AppResult<Vec<MediaDirEntry>> {
        let prefix = match parent_path
            .map(str::trim)
            .filter(|p| !p.is_empty() && *p != "/")
        {
            Some(raw) => Some(normalize_relative_path(raw)?),
            None => None,
        };

        let summaries = self.repo.list_media_items().await?;
        let mut folders: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut entries = Vec::new();

        for summary in summaries {
            let Ok(rel) = normalize_relative_path(&summary.item.library_dir_rel_path) else {
                continue;
            };
            let rest = match prefix.as_deref() {
                None => rel.as_str(),
                Some(parent) => match rel.strip_prefix(parent).and_then(|s| s.strip_prefix('/')) {
                    Some(rest) if !rest.is_empty() => rest,
                    _ => continue,
                },
            };

            if let Some((folder_name, _)) = rest.split_once('/') {
                let set = folders.entry(folder_name.to_owned()).or_default();
                for drive_id in &summary.drive_ids {
                    set.insert(drive_id.clone());
                }
            } else {
                let candidate = self.summary_to_candidate(summary);
                entries.push(MediaDirEntry {
                    dir_id: candidate.media_item_id.to_string(),
                    display_name: rest.to_owned(),
                    deletable: true,
                    relative_path: Some(candidate.relative_path),
                    media_item_id: Some(candidate.media_item_id),
                    media_type: Some(candidate.media_type),
                    tmdb_id: Some(candidate.tmdb_id),
                    title: Some(candidate.title),
                    year: candidate.year,
                    library_file_count: Some(candidate.library_file_count),
                    drive_ids: candidate.drive_ids,
                    drives: candidate.drives,
                });
            }
        }

        for (folder_name, drive_set) in folders {
            let dir_id = match prefix.as_deref() {
                None => folder_name.clone(),
                Some(parent) => format!("{parent}/{folder_name}"),
            };
            let drive_ids: Vec<String> = drive_set.into_iter().collect();
            let drives = self.drive_badges(&drive_ids);
            entries.push(MediaDirEntry {
                dir_id,
                display_name: folder_name,
                deletable: false,
                relative_path: None,
                media_item_id: None,
                media_type: None,
                tmdb_id: None,
                title: None,
                year: None,
                library_file_count: None,
                drive_ids,
                drives,
            });
        }

        entries.sort_by(|left, right| {
            left.deletable
                .cmp(&right.deletable)
                .then_with(|| left.display_name.cmp(&right.display_name))
                .then_with(|| left.dir_id.cmp(&right.dir_id))
        });

        Ok(entries)
    }

    pub async fn delete_media_items(&self, targets: &[DeleteMediaTarget]) -> AppResult<()> {
        if targets.is_empty() {
            return Err(AppError::InvalidParameter("items is empty".to_owned()));
        }

        let mut updates = Vec::new();
        let mut result = Ok(());

        for target in targets {
            match self.delete_single_target(target).await {
                Ok(update) => updates.push(update),
                Err(err) => {
                    result = Err(err);
                    break;
                }
            }
        }

        notify_library_updates(self.notifier.as_ref(), &updates).await;
        result
    }

    async fn delete_single_target(
        &self,
        target: &DeleteMediaTarget,
    ) -> AppResult<LibraryMediaUpdate> {
        let initial_tree = self.resolve_target_tree(target).await?;
        let media_type = initial_tree.item.media_type;
        let tmdb_id = initial_tree.item.tmdb_id;
        let mut lock_drive_ids = collect_tree_drive_ids(&initial_tree);

        loop {
            let session = self.locks.session();
            let drive_refs: Vec<&str> = lock_drive_ids.iter().map(String::as_str).collect();
            let _drive_guards = session.acquire_drives_shared(&drive_refs).await?;
            let _media_guard = session.acquire_media(media_type, tmdb_id).await?;

            let Some(locked_tree) = self.repo.get_media_item_tree(media_type, tmdb_id).await?
            else {
                return Err(AppError::NotFound(format!(
                    "media item ({media_type}, {tmdb_id}) not found"
                )));
            };

            let actual_drive_ids = collect_tree_drive_ids(&locked_tree);
            if !actual_drive_ids.is_subset(&lock_drive_ids) {
                lock_drive_ids.extend(actual_drive_ids);
                continue;
            }

            return self.execute_locked_delete(&locked_tree).await;
        }
    }

    async fn resolve_target_tree(&self, target: &DeleteMediaTarget) -> AppResult<MediaItemTree> {
        match target {
            DeleteMediaTarget::MediaItemId {
                media_item_id,
                expected_relative_path,
            } => {
                if *media_item_id <= 0 {
                    return Err(AppError::InvalidParameter(
                        "media_item_id must be positive".to_owned(),
                    ));
                }
                let expected_norm = match expected_relative_path {
                    Some(raw) => {
                        let norm = normalize_relative_path(raw)?;
                        ensure_media_relative_path(&norm)?;
                        Some(norm)
                    }
                    None => None,
                };
                let tree = self
                    .repo
                    .get_media_item_tree_by_id(*media_item_id)
                    .await?
                    .ok_or_else(|| {
                        AppError::NotFound(format!("media item {media_item_id} not found"))
                    })?;
                if let Some(expected) = expected_norm {
                    let actual = normalize_relative_path(&tree.item.library_dir_rel_path)?;
                    if actual != expected {
                        return Err(AppError::InvalidParameter(format!(
                            "relative_path '{expected}' does not match media item {media_item_id} ('{actual}')"
                        )));
                    }
                }
                Ok(tree)
            }
            DeleteMediaTarget::Tmdb {
                media_type,
                tmdb_id,
            } => self
                .repo
                .get_media_item_tree(*media_type, *tmdb_id)
                .await?
                .ok_or_else(|| {
                    AppError::NotFound(format!("media item ({media_type}, {tmdb_id}) not found"))
                }),
            DeleteMediaTarget::RelativePath { relative_path } => {
                let norm = normalize_relative_path(relative_path)?;
                ensure_media_relative_path(&norm)?;
                let summaries = self.repo.list_media_items().await?;
                let matched = summaries
                    .into_iter()
                    .find(|summary| {
                        normalize_relative_path(&summary.item.library_dir_rel_path)
                            .is_ok_and(|path| path == norm)
                    })
                    .ok_or_else(|| {
                        AppError::NotFound(format!("media directory not found: {norm}"))
                    })?;
                self.repo
                    .get_media_item_tree_by_id(matched.item.id)
                    .await?
                    .ok_or_else(|| AppError::NotFound(format!("media directory not found: {norm}")))
            }
        }
    }

    async fn execute_locked_delete(&self, tree: &MediaItemTree) -> AppResult<LibraryMediaUpdate> {
        let bound_records = collect_bound_records(tree);
        let mut files_by_drive: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for record in &bound_records {
            let ids = files_by_drive
                .entry(record.drive_file.drive_id.clone())
                .or_default();
            if !ids.contains(&record.drive_file.remote_file_id) {
                ids.push(record.drive_file.remote_file_id.clone());
            }
        }

        let mut registered_drives: Vec<(String, RegisteredDrive, Vec<String>)> =
            Vec::with_capacity(files_by_drive.len());
        for (drive_id, file_ids) in files_by_drive {
            let registered = self.drives.get_drive(&drive_id).ok_or_else(|| {
                AppError::NotFound(format!("library drive '{drive_id}' not found in registry"))
            })?;
            registered_drives.push((drive_id, registered, file_ids));
        }

        for (drive_id, registered, file_ids) in &registered_drives {
            if !file_ids.is_empty() {
                registered.gateway.trash_library_files(file_ids).await?;
            }

            let remote_media_dir =
                join_remote_subpath(&registered.remote_path, &tree.item.library_dir_rel_path);
            self.trash_empty_remote_media_dir_if_cached(drive_id, registered, &remote_media_dir)
                .await;
        }

        self.repo.delete_media_item(tree.item.id).await?;

        for (drive_id, registered, _) in &registered_drives {
            let remote_media_dir =
                join_remote_subpath(&registered.remote_path, &tree.item.library_dir_rel_path);
            self.repo
                .invalidate_drive_dir_subtree(drive_id, &remote_media_dir)
                .await?;
        }

        for record in &bound_records {
            let local_file = local_file_path_for_library_file(
                &self.local_path,
                &record.library_file.logical_rel_path,
                record.library_file.file_role,
                &record.library_file.extension,
            );
            self.file_store
                .remove_file_if_exists(local_file.as_str())
                .await?;
        }

        let local_media_dir = join_local_path(&self.local_path, &tree.item.library_dir_rel_path);
        self.file_store
            .remove_dir_all_if_exists(local_media_dir.as_str())
            .await?;

        Ok(LibraryMediaUpdate {
            path: local_media_dir,
            kind: LibraryMediaUpdateKind::Deleted,
        })
    }

    async fn trash_empty_remote_media_dir_if_cached(
        &self,
        drive_id: &str,
        drive: &RegisteredDrive,
        remote_media_dir: &str,
    ) {
        let Ok(Some(media_dir_id)) = self
            .repo
            .resolve_drive_dir_id(drive_id, remote_media_dir)
            .await
        else {
            return;
        };

        match is_remote_dir_empty_of_files(drive.gateway.as_ref(), &media_dir_id).await {
            Ok(true) => {
                if let Err(err) = drive.gateway.trash_library_files(&[media_dir_id]).await {
                    warn!(
                        drive_id,
                        remote_media_dir,
                        error = %err,
                        "Failed to trash empty remote media directory after deleting files"
                    );
                }
            }
            Ok(false) => {}
            Err(err) => {
                warn!(
                    drive_id,
                    remote_media_dir,
                    error = %err,
                    "Failed to inspect remote media directory emptiness after deleting files"
                );
            }
        }
    }

    fn summary_to_candidate(&self, summary: MediaItemSummary) -> MediaDeleteCandidate {
        let display_name =
            display_name_from_rel_path(&summary.item.library_dir_rel_path, &summary.item.title);
        let drives = self.drive_badges(&summary.drive_ids);
        MediaDeleteCandidate {
            media_item_id: summary.item.id,
            media_type: summary.item.media_type,
            tmdb_id: summary.item.tmdb_id,
            title: summary.item.title,
            year: summary.item.year,
            relative_path: summary.item.library_dir_rel_path,
            display_name,
            library_file_count: summary.library_file_count,
            drive_ids: summary.drive_ids,
            drives,
        }
    }

    fn tree_to_candidate(&self, tree: &MediaItemTree) -> MediaDeleteCandidate {
        let drive_ids: Vec<String> = collect_tree_drive_ids(tree).into_iter().collect();
        let file_count = u64::try_from(collect_bound_records(tree).len()).unwrap_or(u64::MAX);
        let display_name =
            display_name_from_rel_path(&tree.item.library_dir_rel_path, &tree.item.title);
        let drives = self.drive_badges(&drive_ids);
        MediaDeleteCandidate {
            media_item_id: tree.item.id,
            media_type: tree.item.media_type,
            tmdb_id: tree.item.tmdb_id,
            title: tree.item.title.clone(),
            year: tree.item.year.clone(),
            relative_path: tree.item.library_dir_rel_path.clone(),
            display_name,
            library_file_count: file_count,
            drive_ids,
            drives,
        }
    }

    fn drive_badges(&self, drive_ids: &[String]) -> Vec<MediaDriveBadge> {
        drive_ids
            .iter()
            .map(|drive_id| match self.drives.get_drive(drive_id) {
                Some(registered) => MediaDriveBadge {
                    drive_id: registered.drive_id,
                    drive_name: registered.name,
                    provider: Some(registered.provider),
                },
                None => MediaDriveBadge {
                    drive_id: drive_id.clone(),
                    drive_name: drive_id.clone(),
                    provider: None,
                },
            })
            .collect()
    }
}

async fn is_remote_dir_empty_of_files(
    gateway: &dyn crate::application::ports::LibraryGateway,
    root_dir_id: &str,
) -> AppResult<bool> {
    let mut stack = vec![root_dir_id.to_owned()];
    let mut visited = BTreeSet::new();
    while let Some(dir_id) = stack.pop() {
        if !visited.insert(dir_id.clone()) {
            continue;
        }
        let children = gateway.list_library_files(&dir_id).await?;
        for child in children {
            if !child.is_dir {
                return Ok(false);
            }
            stack.push(child.file_id);
        }
    }
    Ok(true)
}

fn collect_bound_records(
    tree: &MediaItemTree,
) -> Vec<&crate::application::ports::LibraryFileWithDriveRecord> {
    let mut out = Vec::with_capacity(tree.movie_files.len());
    out.extend(tree.movie_files.iter());
    for season in &tree.seasons {
        for episode in &season.episodes {
            out.extend(episode.files.iter());
        }
    }
    out
}

fn collect_tree_drive_ids(tree: &MediaItemTree) -> BTreeSet<String> {
    collect_bound_records(tree)
        .into_iter()
        .map(|rec| rec.drive_file.drive_id.clone())
        .collect()
}

fn display_name_from_rel_path(rel_path: &str, fallback_title: &str) -> String {
    rel_path
        .trim()
        .trim_matches('/')
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_title)
        .to_owned()
}

fn ensure_media_relative_path(relative_path: &str) -> AppResult<()> {
    let display_name = relative_path.rsplit('/').next().unwrap_or(relative_path);
    if !display_name.contains("tmdb-") {
        return Err(AppError::InvalidParameter(format!(
            "not a media directory: {relative_path}"
        )));
    }
    Ok(())
}

pub(crate) fn normalize_relative_path(path: &str) -> AppResult<String> {
    let trimmed = path.trim().trim_matches('/');
    if trimmed.is_empty() {
        return Err(AppError::InvalidParameter(
            "relative_path is empty".to_owned(),
        ));
    }

    let mut parts = Vec::new();
    for part in trimmed.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(AppError::InvalidParameter(
                "relative_path must not contain '.' or '..'".to_owned(),
            ));
        }
        parts.push(part);
    }

    Ok(parts.join("/"))
}

fn join_remote_subpath(remote_root: &str, rel_path: &str) -> String {
    let norm_root = normalize_remote_path(remote_root);
    let clean_rel = rel_path.trim().trim_matches('/');
    if clean_rel.is_empty() {
        norm_root
    } else if norm_root == "/" {
        format!("/{clean_rel}")
    } else {
        format!("{norm_root}/{clean_rel}")
    }
}

fn join_local_path(local_root: &str, rel_path: &str) -> String {
    let trimmed_root = local_root.trim().trim_end_matches('/');
    let clean_rel = rel_path.trim().trim_matches('/');
    if clean_rel.is_empty() {
        if trimmed_root.is_empty() {
            "/".to_owned()
        } else {
            trimmed_root.to_owned()
        }
    } else if trimmed_root.is_empty() {
        format!("/{clean_rel}")
    } else {
        format!("{trimmed_root}/{clean_rel}")
    }
}

fn local_file_path_for_library_file(
    local_root: &str,
    logical_rel_path: &str,
    file_role: LibraryFileRole,
    extension: &str,
) -> String {
    let joined = join_local_path(local_root, logical_rel_path);
    match file_role {
        LibraryFileRole::Video => {
            let ext = extension.trim();
            let stem = if !ext.is_empty() {
                let dot_ext = if ext.starts_with('.') {
                    ext.to_owned()
                } else {
                    format!(".{ext}")
                };
                joined.strip_suffix(&dot_ext).unwrap_or(&joined)
            } else {
                joined.rsplit_once('.').map(|(s, _)| s).unwrap_or(&joined)
            };
            format!("{stem}.strm")
        }
        LibraryFileRole::Subtitle => joined,
    }
}

#[cfg(test)]
#[path = "delete_media_tests.rs"]
mod tests;
