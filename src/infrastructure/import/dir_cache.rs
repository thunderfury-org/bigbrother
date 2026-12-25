use std::{collections::HashMap, future::Future};

use tokio::sync::RwLock;

use bigbrother_domain::error::{AppError, AppResult};

#[derive(Default)]
pub(super) struct LibraryDirCache {
    path_to_id: HashMap<String, String>,
    id_to_path: HashMap<String, String>,
    children: HashMap<String, HashMap<String, String>>,
}

impl LibraryDirCache {
    pub(super) fn new() -> Self {
        let mut cache = Self::default();
        cache.path_to_id.insert(String::new(), "0".to_owned());
        cache.id_to_path.insert("0".to_owned(), String::new());
        cache
    }

    pub(super) fn get_path(&self, path: &str) -> Option<String> {
        self.path_to_id.get(path).cloned()
    }

    pub(super) fn get_child(&self, parent_id: &str, name: &str) -> Option<String> {
        self.children.get(parent_id)?.get(name).cloned()
    }

    pub(super) fn put_dir(&mut self, path: &str, id: &str) {
        if let Some(old_path) = self.id_to_path.insert(id.to_owned(), path.to_owned())
            && old_path != path
        {
            self.path_to_id.remove(&old_path);
        }
        self.path_to_id.insert(path.to_owned(), id.to_owned());
    }

    pub(super) fn put_child(&mut self, parent_id: &str, name: &str, id: &str) {
        self.children
            .entry(parent_id.to_owned())
            .or_default()
            .insert(name.to_owned(), id.to_owned());
        if let Some(parent_path) = self.id_to_path.get(parent_id).cloned() {
            self.put_dir(&join_dir_path(&parent_path, name), id);
        }
    }

    pub(super) fn put_children(&mut self, parent_id: &str, dirs: HashMap<String, String>) {
        if let Some(old) = self.children.remove(parent_id) {
            for (name, id) in old {
                if dirs.get(&name) != Some(&id) {
                    self.remove_ids(&[id]);
                }
            }
        }
        for (name, id) in &dirs {
            self.put_child(parent_id, name, id);
        }
        self.children.insert(parent_id.to_owned(), dirs);
    }

    pub(super) fn remove_ids(&mut self, ids: &[String]) {
        let mut to_remove = ids.to_vec();
        let mut index = 0;
        while index < to_remove.len() {
            let id = to_remove[index].clone();
            index += 1;
            if let Some(path) = self.id_to_path.remove(&id) {
                self.path_to_id.remove(&path);
                if !path.is_empty() {
                    let prefix = format!("{path}/");
                    let descendants = self
                        .path_to_id
                        .iter()
                        .filter(|(child_path, _)| child_path.starts_with(&prefix))
                        .map(|(_, child_id)| child_id.clone())
                        .collect::<Vec<_>>();
                    for child_id in descendants {
                        if !to_remove.contains(&child_id) {
                            to_remove.push(child_id);
                        }
                    }
                }
            }
            self.children.remove(&id);
            for children in self.children.values_mut() {
                children.retain(|_, child_id| child_id != &id);
            }
        }
    }
}

pub(super) fn path_parts(path: &str) -> Vec<&str> {
    path.split('/').filter(|part| !part.is_empty()).collect()
}

pub(super) fn normalize_dir_path(path: &str) -> String {
    let parts = path_parts(path);
    if parts.is_empty() {
        String::new()
    } else {
        format!("/{}", parts.join("/"))
    }
}

pub(super) fn join_dir_path(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        format!("/{name}")
    } else {
        format!("{parent}/{name}")
    }
}

pub(super) async fn invalidate_dir_cache(
    dir_cache: &RwLock<LibraryDirCache>,
    dir_id: &str,
    remote_path: &str,
) {
    let normalized = normalize_dir_path(remote_path);
    let mut cache = dir_cache.write().await;
    let mut ids = Vec::new();
    if !dir_id.is_empty() && dir_id != "0" {
        ids.push(dir_id.to_owned());
    }
    if let Some(cached_id) = cache.get_path(&normalized)
        && cached_id != "0"
        && !ids.contains(&cached_id)
    {
        ids.push(cached_id);
    }
    if !ids.is_empty() {
        cache.remove_ids(&ids);
    }
}

pub(super) enum MkdirOutcome {
    Created(String),
    AlreadyExists,
    Err(AppError),
}

pub(super) async fn resolve_dir_walk<ListFn, ListFut, MkdirFn, MkdirFut>(
    dir_cache: &RwLock<LibraryDirCache>,
    path: &str,
    create: bool,
    mut list_and_cache_dirs: ListFn,
    mut mkdir: MkdirFn,
) -> AppResult<Option<String>>
where
    ListFn: FnMut(String) -> ListFut,
    ListFut: Future<Output = AppResult<HashMap<String, String>>>,
    MkdirFn: FnMut(String, String) -> MkdirFut,
    MkdirFut: Future<Output = MkdirOutcome>,
{
    let max_attempts = path_parts(path).len().max(1);
    for attempt in 0..=max_attempts {
        match resolve_dir_walk_once(
            dir_cache,
            path,
            create,
            &mut list_and_cache_dirs,
            &mut mkdir,
        )
        .await
        {
            Ok(result) => return Ok(result),
            Err((Some(stale_dir_id), err))
                if attempt < max_attempts && matches!(err, AppError::NotFound(_)) =>
            {
                dir_cache.write().await.remove_ids(&[stale_dir_id]);
            }
            Err((_, err)) => return Err(err),
        }
    }
    unreachable!("loop returns when attempt == max_attempts")
}

async fn resolve_dir_walk_once<ListFn, ListFut, MkdirFn, MkdirFut>(
    dir_cache: &RwLock<LibraryDirCache>,
    path: &str,
    create: bool,
    list_and_cache_dirs: &mut ListFn,
    mkdir: &mut MkdirFn,
) -> Result<Option<String>, (Option<String>, AppError)>
where
    ListFn: FnMut(String) -> ListFut,
    ListFut: Future<Output = AppResult<HashMap<String, String>>>,
    MkdirFn: FnMut(String, String) -> MkdirFut,
    MkdirFut: Future<Output = MkdirOutcome>,
{
    let normalized = normalize_dir_path(path);
    if let Some(id) = dir_cache.read().await.get_path(&normalized) {
        return Ok(Some(id));
    }

    let parts = path_parts(path);
    if parts.is_empty() {
        return Ok(Some("0".to_owned()));
    }

    let mut current_id = "0".to_owned();
    let mut current_path = String::new();
    for part in parts {
        let next_path = join_dir_path(&current_path, part);
        {
            let cache = dir_cache.read().await;
            if let Some(id) = cache.get_path(&next_path) {
                current_id = id;
                current_path = next_path;
                continue;
            }
            if let Some(id) = cache.get_child(&current_id, part) {
                drop(cache);
                dir_cache.write().await.put_dir(&next_path, &id);
                current_id = id;
                current_path = next_path;
                continue;
            }
        }

        let stale_candidate = (current_id != "0").then(|| current_id.clone());
        let dirs = list_and_cache_dirs(current_id.clone())
            .await
            .map_err(|err| (stale_candidate.clone(), err))?;
        if let Some(id) = dirs.get(part).cloned() {
            current_id = id;
            current_path = next_path;
            continue;
        }

        if !create {
            return Ok(None);
        }

        let created_id = match mkdir(current_id.clone(), part.to_owned()).await {
            MkdirOutcome::Created(id) => id,
            MkdirOutcome::AlreadyExists => {
                let dirs = list_and_cache_dirs(current_id.clone())
                    .await
                    .map_err(|err| (stale_candidate.clone(), err))?;
                dirs.get(part)
                    .cloned()
                    .ok_or_else(|| {
                        AppError::NotFound(format!(
                            "folder {part} not found in parent {current_id}"
                        ))
                    })
                    .map_err(|err| (stale_candidate.clone(), err))?
            }
            MkdirOutcome::Err(err) => return Err((stale_candidate, err)),
        };
        dir_cache
            .write()
            .await
            .put_child(&current_id, part, &created_id);
        current_id = created_id;
        current_path = next_path;
    }

    Ok(Some(current_id))
}
