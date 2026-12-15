use crate::{
    application::{
        import_local_store::ImportLocalStore,
        ports::{
            LibraryGateway, LibraryGatewayHandle, LibraryMediaUpdate, LibraryMediaUpdateKind,
            LibraryUpdateNotifierHandle, MediaDirectoryRecord, notify_library_updates,
        },
    },
    error::{AppError, AppResult},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaDeleteCandidate {
    pub dir_id: String,
    pub remote_path: String,
    pub relative_path: String,
    pub display_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaDirEntry {
    pub dir_id: String,
    pub display_name: String,
    pub deletable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaDirDeleteItem {
    pub dir_id: String,
    pub relative_path: String,
}

#[derive(Clone)]
pub struct DeleteMediaService {
    library: LibraryGatewayHandle,
    local: ImportLocalStore,
    notifier: LibraryUpdateNotifierHandle,
    root_path: String,
}

impl DeleteMediaService {
    pub fn new(
        library: impl LibraryGateway + 'static,
        local: ImportLocalStore,
        root_path: String,
        notifier: LibraryUpdateNotifierHandle,
    ) -> Self {
        Self {
            library: std::sync::Arc::new(library),
            local,
            notifier,
            root_path,
        }
    }
}

impl DeleteMediaService {
    pub async fn search_candidates(&self, keyword: &str) -> AppResult<Vec<MediaDeleteCandidate>> {
        let keyword = keyword.trim();
        if keyword.is_empty() {
            return Err(AppError::InvalidParameter("keyword is empty".to_owned()));
        }

        let root = normalize_root_path(self.root_path.as_str());
        let mut candidates = self
            .library
            .search_media_dirs(keyword)
            .await?
            .into_iter()
            .filter(|record| is_deletable_media_name(&record.display_name))
            .filter_map(|record| to_candidate(record, root.as_str()))
            .collect::<Vec<_>>();

        candidates.sort_by(|left, right| {
            left.display_name
                .cmp(&right.display_name)
                .then_with(|| left.relative_path.cmp(&right.relative_path))
        });
        candidates.truncate(10);

        Ok(candidates)
    }

    pub async fn list_children(&self, parent_id: Option<&str>) -> AppResult<Vec<MediaDirEntry>> {
        let dir_id = match parent_id {
            Some(id) => id.to_owned(),
            None => {
                let root = normalize_root_path(self.root_path.as_str());
                self.library
                    .get_library_dir_id_by_path(root.as_str())
                    .await?
                    .ok_or_else(|| AppError::NotFound(format!("library root not found: {root}")))?
            }
        };

        let mut entries = self
            .library
            .list_library_files(dir_id.as_str())
            .await?
            .into_iter()
            .filter(|file| file.is_dir)
            .map(|file| MediaDirEntry {
                dir_id: file.file_id,
                display_name: file.file_name.clone(),
                deletable: is_deletable_media_name(&file.file_name),
            })
            .collect::<Vec<_>>();
        entries.sort_by(|left, right| left.display_name.cmp(&right.display_name));
        Ok(entries)
    }

    pub async fn delete_dirs(&self, items: &[MediaDirDeleteItem]) -> AppResult<()> {
        if items.is_empty() {
            return Err(AppError::InvalidParameter("items is empty".to_owned()));
        }

        let root = normalize_root_path(self.root_path.as_str());
        let mut candidates = Vec::with_capacity(items.len());
        for item in items {
            candidates.push(candidate_from_relative_path(
                item.dir_id.clone(),
                item.relative_path.as_str(),
                root.as_str(),
            )?);
        }

        let dir_ids = candidates
            .iter()
            .map(|candidate| candidate.dir_id.clone())
            .collect::<Vec<_>>();
        self.library.trash_library_files(&dir_ids).await?;

        let mut updates = Vec::new();
        let mut result = Ok(());
        for candidate in &candidates {
            let local_path = self
                .local
                .local_path_for_remote(candidate.remote_path.as_str());
            match self
                .local
                .remove_local_dir_if_exists(local_path.as_str())
                .await
            {
                Ok(()) => updates.push(LibraryMediaUpdate {
                    path: local_path,
                    kind: LibraryMediaUpdateKind::Deleted,
                }),
                Err(error) => {
                    result = Err(error);
                    break;
                }
            }
        }
        notify_library_updates(self.notifier.as_ref(), &updates).await;
        result
    }
}

fn is_deletable_media_name(name: &str) -> bool {
    name.contains("tmdb-")
}

fn candidate_from_relative_path(
    dir_id: String,
    relative_path: &str,
    root_path: &str,
) -> AppResult<MediaDeleteCandidate> {
    let relative_path = normalize_relative_path(relative_path)?;
    let display_name = relative_path
        .rsplit('/')
        .next()
        .unwrap_or(relative_path.as_str())
        .to_owned();
    if !is_deletable_media_name(&display_name) {
        return Err(AppError::InvalidParameter(format!(
            "not a media directory: {relative_path}"
        )));
    }

    let remote_path = if root_path == "/" {
        format!("/{relative_path}")
    } else {
        format!("{root_path}/{relative_path}")
    };

    Ok(MediaDeleteCandidate {
        dir_id,
        remote_path,
        relative_path,
        display_name,
    })
}

fn normalize_relative_path(path: &str) -> AppResult<String> {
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

fn to_candidate(record: MediaDirectoryRecord, root_path: &str) -> Option<MediaDeleteCandidate> {
    let normalized_remote_path = normalize_root_path(record.remote_path.as_str());
    let relative_path = strip_root_prefix(normalized_remote_path.as_str(), root_path)?.to_owned();

    Some(MediaDeleteCandidate {
        dir_id: record.dir_id,
        remote_path: normalized_remote_path,
        relative_path,
        display_name: record.display_name,
    })
}

fn strip_root_prefix<'a>(path: &'a str, root_path: &str) -> Option<&'a str> {
    if root_path == "/" {
        let relative = path.trim_start_matches('/');
        return (!relative.is_empty()).then_some(relative);
    }

    let remainder = path.strip_prefix(root_path)?;
    let relative = remainder.strip_prefix('/')?;
    (!relative.is_empty()).then_some(relative)
}

fn normalize_root_path(path: &str) -> String {
    let trimmed = path.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else if trimmed.starts_with('/') {
        trimmed.to_owned()
    } else {
        format!("/{trimmed}")
    }
}

#[cfg(test)]
#[path = "delete_media_tests.rs"]
mod tests;
