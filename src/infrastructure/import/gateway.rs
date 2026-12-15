use std::{collections::HashMap, sync::Arc, time::Duration};

use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use tokio::sync::RwLock;
use tracing::warn;

use crate::{
    application::ports::{DownloadUrlRequest, DownloadUrlSource, LibraryGateway, MetadataCatalog},
    domain::import::{
        Genre, LibraryFile, MovieDetail, SearchMovieResult, SearchTvResult, Season, TvDetail,
    },
    domain::share::FileHash,
    error::{AppError, AppResult},
    infrastructure::{
        cache::Cache,
        client::{RequestError, pan123, tmdb},
    },
};

#[derive(Clone)]
pub struct PanLibraryGateway {
    pan123: pan123::Client,
    dir_cache: Arc<RwLock<LibraryDirCache>>,
}

#[derive(Default)]
struct LibraryDirCache {
    path_to_id: HashMap<String, String>,
    id_to_path: HashMap<String, String>,
    children: HashMap<String, HashMap<String, String>>,
}

#[derive(Clone)]
pub struct TmdbMetadataGateway {
    tmdb: tmdb::Client,
    cache: Option<Cache>,
}

fn parse_pan123_id(raw: &str, field: &str) -> AppResult<i64> {
    raw.trim()
        .parse::<i64>()
        .map_err(|_| AppError::InvalidParameter(format!("invalid pan123 {field}: {raw}")))
}

impl PanLibraryGateway {
    pub fn new(pan123: pan123::Client) -> Self {
        Self {
            pan123,
            dir_cache: Arc::new(RwLock::new(LibraryDirCache::new())),
        }
    }

    pub fn pan123_client(&self) -> pan123::Client {
        self.pan123.clone()
    }

    pub fn clone_with_client(&self, pan123: pan123::Client) -> Self {
        Self {
            pan123,
            dir_cache: self.dir_cache.clone(),
        }
    }

    async fn resolve_dir(&self, path: &str, create: bool) -> AppResult<Option<String>> {
        let max_attempts = path_parts(path).len().max(1);
        for attempt in 0..=max_attempts {
            match self.resolve_dir_once(path, create).await {
                Ok(result) => return Ok(result),
                Err((Some(stale_dir_id), err))
                    if attempt < max_attempts && matches!(err, AppError::NotFound(_)) =>
                {
                    self.dir_cache.write().await.remove_ids(&[stale_dir_id]);
                }
                Err((_, err)) => return Err(err),
            }
        }
        unreachable!("loop returns when attempt == max_attempts")
    }

    async fn resolve_dir_once(
        &self,
        path: &str,
        create: bool,
    ) -> Result<Option<String>, (Option<String>, AppError)> {
        let normalized = normalize_dir_path(path);
        {
            let cache = self.dir_cache.read().await;
            if let Some(id) = cache.get_path(&normalized) {
                return Ok(Some(id));
            }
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
                let cache = self.dir_cache.read().await;
                if let Some(id) = cache.get_path(&next_path) {
                    current_id = id;
                    current_path = next_path;
                    continue;
                }
                if let Some(id) = cache.get_child(&current_id, part) {
                    drop(cache);
                    self.dir_cache.write().await.put_dir(&next_path, &id);
                    current_id = id;
                    current_path = next_path;
                    continue;
                }
            }

            let stale_candidate = (current_id != "0").then(|| current_id.clone());
            let files = self
                .list_and_cache(&current_id)
                .await
                .map_err(|err| (stale_candidate.clone(), err))?;
            if let Some(id) = files
                .iter()
                .find(|file| file.is_dir() && file.file_name == part)
                .map(|file| file.file_id.to_string())
            {
                current_id = id;
                current_path = next_path;
                continue;
            }

            if !create {
                return Ok(None);
            }

            let parent_num =
                parse_pan123_id(&current_id, "parent_dir_id").map_err(|err| (None, err))?;
            let created_id = match self.pan123.mkdir(parent_num, part).await {
                Ok(id) => id.to_string(),
                Err(RequestError::AlreadyExists) => {
                    let files = self
                        .list_and_cache(&current_id)
                        .await
                        .map_err(|err| (stale_candidate.clone(), err))?;
                    files
                        .iter()
                        .find(|file| file.is_dir() && file.file_name == part)
                        .map(|file| file.file_id.to_string())
                        .ok_or_else(|| {
                            AppError::from(RequestError::NotFound(format!(
                                "folder {part} not found in parent {current_id}"
                            )))
                        })
                        .map_err(|err| (stale_candidate.clone(), err))?
                }
                Err(err) => return Err((stale_candidate, err.into())),
            };
            self.dir_cache
                .write()
                .await
                .put_child(&current_id, part, &created_id);
            current_id = created_id;
            current_path = next_path;
        }

        Ok(Some(current_id))
    }

    async fn list_and_cache(&self, dir_id: &str) -> AppResult<Vec<pan123::File>> {
        let dir_num = parse_pan123_id(dir_id, "dir_id")?;
        let files = self.pan123.list(dir_num).await?;
        let dirs = files
            .iter()
            .filter(|file| file.is_dir())
            .map(|file| (file.file_name.clone(), file.file_id.to_string()))
            .collect::<HashMap<_, _>>();
        self.dir_cache.write().await.put_children(dir_id, dirs);
        Ok(files)
    }
}

impl LibraryDirCache {
    fn new() -> Self {
        let mut cache = Self::default();
        cache.path_to_id.insert(String::new(), "0".to_owned());
        cache.id_to_path.insert("0".to_owned(), String::new());
        cache
    }

    fn get_path(&self, path: &str) -> Option<String> {
        self.path_to_id.get(path).cloned()
    }

    fn get_child(&self, parent_id: &str, name: &str) -> Option<String> {
        self.children.get(parent_id)?.get(name).cloned()
    }

    fn put_dir(&mut self, path: &str, id: &str) {
        if let Some(old_path) = self.id_to_path.insert(id.to_owned(), path.to_owned())
            && old_path != path
        {
            self.path_to_id.remove(&old_path);
        }
        self.path_to_id.insert(path.to_owned(), id.to_owned());
    }

    fn put_child(&mut self, parent_id: &str, name: &str, id: &str) {
        self.children
            .entry(parent_id.to_owned())
            .or_default()
            .insert(name.to_owned(), id.to_owned());
        if let Some(parent_path) = self.id_to_path.get(parent_id).cloned() {
            self.put_dir(&join_dir_path(&parent_path, name), id);
        }
    }

    fn put_children(&mut self, parent_id: &str, dirs: HashMap<String, String>) {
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

    fn remove_ids(&mut self, ids: &[String]) {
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

fn path_parts(path: &str) -> Vec<&str> {
    path.split('/').filter(|part| !part.is_empty()).collect()
}

fn normalize_dir_path(path: &str) -> String {
    let parts = path_parts(path);
    if parts.is_empty() {
        String::new()
    } else {
        format!("/{}", parts.join("/"))
    }
}

fn join_dir_path(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        format!("/{name}")
    } else {
        format!("{parent}/{name}")
    }
}

const TMDB_EMPTY_TTL: Duration = Duration::from_secs(60 * 60);
const TMDB_SEARCH_TTL: Duration = Duration::from_secs(12 * 60 * 60);
const TMDB_TV_DETAIL_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const TMDB_MOVIE_DETAIL_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);

fn tmdb_search_cache_key(kind: &str, title: &str, year: &str) -> String {
    let digest = Sha256::digest(format!("{year}\0{title}"));
    format!("tmdb:{kind}:search:{}", hex::encode(digest))
}

fn tmdb_movie_detail_cache_key(id: u32) -> String {
    format!("tmdb:movie:detail:{id}")
}

fn tmdb_tv_detail_cache_key(id: u32) -> String {
    format!("tmdb:tv:detail:{id}")
}

impl TmdbMetadataGateway {
    pub fn new(tmdb: tmdb::Client) -> Self {
        Self { tmdb, cache: None }
    }

    pub fn with_cache(self, cache: Cache) -> Self {
        Self {
            tmdb: self.tmdb,
            cache: Some(cache),
        }
    }

    async fn get_cached<V: DeserializeOwned + Send>(&self, key: &str) -> Option<V> {
        let cache = self.cache.as_ref()?;
        match cache.get::<V>(key).await {
            Ok(value) => value,
            Err(err) => {
                warn!(key, error = %err, "invalid tmdb cache entry, refetching");
                if let Err(delete_err) = cache.delete(key).await {
                    warn!(key, error = %delete_err, "failed to delete invalid tmdb cache entry");
                }
                None
            }
        }
    }

    async fn set_cached<V: Serialize + Send + Sync>(&self, key: &str, value: &V, ttl: Duration) {
        let Some(cache) = &self.cache else {
            return;
        };
        if let Err(err) = cache.set(key, value, Some(ttl)).await {
            warn!(key, error = %err, "failed to cache tmdb response");
        }
    }
}

impl From<tmdb::Genre> for Genre {
    fn from(value: tmdb::Genre) -> Self {
        Self {
            id: value.id,
            name: value.name,
        }
    }
}

impl From<tmdb::Season> for Season {
    fn from(value: tmdb::Season) -> Self {
        Self {
            id: value.id,
            name: value.name,
            episode_count: value.episode_count,
            season_number: value.season_number,
        }
    }
}

impl From<tmdb::MovieDetail> for MovieDetail {
    fn from(value: tmdb::MovieDetail) -> Self {
        Self {
            id: value.id,
            title: value.title,
            adult: value.adult,
            genres: value.genres.into_iter().map(Into::into).collect(),
            original_language: value.original_language,
            original_title: value.original_title,
            origin_country: value.origin_country,
            release_date: value.release_date,
        }
    }
}

impl From<tmdb::SearchMovieResult> for SearchMovieResult {
    fn from(value: tmdb::SearchMovieResult) -> Self {
        Self {
            id: value.id,
            title: value.title,
            original_title: value.original_title,
            release_date: value.release_date,
            poster_path: value.poster_path,
            overview: value.overview,
        }
    }
}

impl From<tmdb::TvDetail> for TvDetail {
    fn from(value: tmdb::TvDetail) -> Self {
        Self {
            id: value.id,
            name: value.name,
            first_air_date: value.first_air_date,
            number_of_episodes: value.number_of_episodes,
            number_of_seasons: value.number_of_seasons,
            origin_country: value.origin_country,
            original_language: value.original_language,
            original_name: value.original_name,
            genres: value.genres.into_iter().map(Into::into).collect(),
            seasons: value.seasons.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<tmdb::SearchTvResult> for SearchTvResult {
    fn from(value: tmdb::SearchTvResult) -> Self {
        Self {
            id: value.id,
            name: value.name,
            original_name: value.original_name,
            first_air_date: value.first_air_date,
            poster_path: value.poster_path,
            overview: value.overview,
        }
    }
}

impl From<pan123::File> for LibraryFile {
    fn from(value: pan123::File) -> Self {
        let is_dir = value.is_dir();
        Self {
            file_id: value.file_id.to_string(),
            file_name: value.file_name,
            is_dir,
            size: value.size,
            hash: value.etag,
        }
    }
}

fn map_download_url_error(err: RequestError) -> AppError {
    match err {
        RequestError::Unauthorized => {
            AppError::Unauthorized("download url source unauthorized".to_owned())
        }
        RequestError::NotFound(message) | RequestError::ShareCancelled(message) => {
            AppError::NotFound(message)
        }
        err => AppError::ExternalService(format!("failed to get download url: {err}"), false),
    }
}

#[async_trait::async_trait]
impl DownloadUrlSource for PanLibraryGateway {
    fn scopes_download_url_by_user_agent(&self, _drive_id: &str) -> bool {
        false
    }

    async fn get_download_url(&self, request: &DownloadUrlRequest) -> AppResult<String> {
        let file_id = parse_pan123_id(&request.remote_file_id, "file_id")?;
        self.pan123
            .get_download_url(file_id)
            .await
            .map_err(map_download_url_error)
    }
}

#[async_trait::async_trait]
impl LibraryGateway for PanLibraryGateway {
    async fn list_library_files(&self, dir_id: &str) -> AppResult<Vec<LibraryFile>> {
        Ok(self
            .list_and_cache(dir_id)
            .await?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    async fn get_library_dir_id_by_path(&self, path: &str) -> AppResult<Option<String>> {
        self.resolve_dir(path, false).await
    }

    async fn ensure_dir(&self, path: &str) -> AppResult<String> {
        self.resolve_dir(path, true)
            .await?
            .ok_or_else(|| AppError::Internal("ensure_dir must create missing directories".into()))
    }

    async fn list_library_dir_ids(&self, dir_id: &str) -> AppResult<HashMap<String, String>> {
        let dir_num = parse_pan123_id(dir_id, "dir_id")?;
        let dirs = self
            .pan123
            .list_dir_ids(dir_num)
            .await?
            .into_iter()
            .map(|(name, id)| (name, id.to_string()))
            .collect::<HashMap<_, _>>();
        self.dir_cache
            .write()
            .await
            .put_children(dir_id, dirs.clone());
        Ok(dirs)
    }

    async fn mkdir_library_dir(&self, parent_dir_id: &str, folder_name: &str) -> AppResult<String> {
        let parent_num = parse_pan123_id(parent_dir_id, "parent_dir_id")?;
        let id = self
            .pan123
            .mkdir(parent_num, folder_name)
            .await?
            .to_string();
        self.dir_cache
            .write()
            .await
            .put_child(parent_dir_id, folder_name, &id);
        Ok(id)
    }

    async fn trash_library_files(&self, file_ids: &[String]) -> AppResult<()> {
        let numeric_ids = file_ids
            .iter()
            .map(|id| parse_pan123_id(id, "file_id"))
            .collect::<AppResult<Vec<_>>>()?;
        self.pan123.trash_files(&numeric_ids).await?;
        self.dir_cache.write().await.remove_ids(file_ids);
        Ok(())
    }

    async fn upload(
        &self,
        parent_dir_id: &str,
        file_name: &str,
        hash: &FileHash,
        size: u64,
    ) -> AppResult<Option<String>> {
        let parent_num = parse_pan123_id(parent_dir_id, "parent_dir_id")?;
        let uploaded = match hash {
            FileHash::Md5(value) => {
                self.pan123
                    .fast_upload(parent_num, file_name, value, size)
                    .await?
            }
            FileHash::Sha1(value) => {
                self.pan123
                    .fast_upload_with_sha1(parent_num, file_name, value, size)
                    .await?
            }
        };
        Ok(uploaded.map(|id| id.to_string()))
    }

    async fn download_library_file(&self, file_id: &str, local_path: &str) -> AppResult<()> {
        let file_num = parse_pan123_id(file_id, "file_id")?;
        Ok(self.pan123.download_file(file_num, local_path).await?)
    }

    async fn invalidate_dir_cache(&self, dir_id: &str, remote_path: &str) {
        let normalized = normalize_dir_path(remote_path);
        let mut cache = self.dir_cache.write().await;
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
}

#[async_trait::async_trait]
impl MetadataCatalog for TmdbMetadataGateway {
    async fn search_movie(&self, title: &str, year: &str) -> AppResult<Vec<SearchMovieResult>> {
        let key = tmdb_search_cache_key("movie", title, year);
        if let Some(cached) = self.get_cached::<Vec<tmdb::SearchMovieResult>>(&key).await {
            return Ok(cached.into_iter().map(Into::into).collect());
        }

        let results = self.tmdb.search_movie(title, year).await?;
        let ttl = if results.is_empty() {
            TMDB_EMPTY_TTL
        } else {
            TMDB_SEARCH_TTL
        };
        self.set_cached(&key, &results, ttl).await;
        Ok(results.into_iter().map(Into::into).collect())
    }

    async fn get_movie_detail(&self, id: u32) -> AppResult<Option<MovieDetail>> {
        let key = tmdb_movie_detail_cache_key(id);
        if let Some(cached) = self.get_cached::<Option<tmdb::MovieDetail>>(&key).await {
            return Ok(cached.map(Into::into));
        }

        let detail = self.tmdb.get_movie_detail(id).await?;
        let ttl = if detail.is_some() {
            TMDB_MOVIE_DETAIL_TTL
        } else {
            TMDB_EMPTY_TTL
        };
        self.set_cached(&key, &detail, ttl).await;
        Ok(detail.map(Into::into))
    }

    async fn search_tv(&self, title: &str, year: &str) -> AppResult<Vec<SearchTvResult>> {
        let key = tmdb_search_cache_key("tv", title, year);
        if let Some(cached) = self.get_cached::<Vec<tmdb::SearchTvResult>>(&key).await {
            return Ok(cached.into_iter().map(Into::into).collect());
        }

        let results = self.tmdb.search_tv(title, year).await?;
        let ttl = if results.is_empty() {
            TMDB_EMPTY_TTL
        } else {
            TMDB_SEARCH_TTL
        };
        self.set_cached(&key, &results, ttl).await;
        Ok(results.into_iter().map(Into::into).collect())
    }

    async fn get_tv_detail(&self, id: u32) -> AppResult<Option<TvDetail>> {
        let key = tmdb_tv_detail_cache_key(id);
        if let Some(cached) = self.get_cached::<Option<tmdb::TvDetail>>(&key).await {
            return Ok(cached.map(Into::into));
        }

        let detail = self.tmdb.get_tv_detail(id).await?;
        let ttl = if detail.is_some() {
            TMDB_TV_DETAIL_TTL
        } else {
            TMDB_EMPTY_TTL
        };
        self.set_cached(&key, &detail, ttl).await;
        Ok(detail.map(Into::into))
    }
}

#[cfg(test)]
#[path = "gateway_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "tmdb_cache_tests.rs"]
mod tmdb_cache_tests;
