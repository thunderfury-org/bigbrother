use std::{collections::HashMap, sync::Arc, time::Duration};

use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use tokio::sync::RwLock;
use tracing::warn;

use super::dir_cache::{LibraryDirCache, MkdirOutcome, invalidate_dir_cache, resolve_dir_walk};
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
        error_conversions::map_client_request_err,
    },
};

#[derive(Clone)]
pub struct PanLibraryGateway {
    pan123: pan123::Client,
    dir_cache: Arc<RwLock<LibraryDirCache>>,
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
        resolve_dir_walk(
            &self.dir_cache,
            path,
            create,
            |parent_id| async move {
                let files = self.list_and_cache(&parent_id).await?;
                Ok(files
                    .into_iter()
                    .filter(|file| file.is_dir())
                    .map(|file| (file.file_name, file.file_id.to_string()))
                    .collect())
            },
            |parent_id, part| async move {
                let parent_num = match parse_pan123_id(&parent_id, "parent_dir_id") {
                    Ok(n) => n,
                    Err(err) => return MkdirOutcome::Err(err),
                };
                match self.pan123.mkdir(parent_num, &part).await {
                    Ok(id) => MkdirOutcome::Created(id.to_string()),
                    Err(RequestError::AlreadyExists) => MkdirOutcome::AlreadyExists,
                    Err(err) => MkdirOutcome::Err(map_client_request_err(err)),
                }
            },
        )
        .await
    }

    async fn list_and_cache(&self, dir_id: &str) -> AppResult<Vec<pan123::File>> {
        let dir_num = parse_pan123_id(dir_id, "dir_id")?;
        let files = self
            .pan123
            .list(dir_num)
            .await
            .map_err(map_client_request_err)?;
        let dirs = files
            .iter()
            .filter(|file| file.is_dir())
            .map(|file| (file.file_name.clone(), file.file_id.to_string()))
            .collect::<HashMap<_, _>>();
        self.dir_cache.write().await.put_children(dir_id, dirs);
        Ok(files)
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
            provider_meta_json: None,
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

    async fn trash_library_files(&self, file_ids: &[String]) -> AppResult<()> {
        let numeric_ids = file_ids
            .iter()
            .map(|id| parse_pan123_id(id, "file_id"))
            .collect::<AppResult<Vec<_>>>()?;
        self.pan123
            .trash_files(&numeric_ids)
            .await
            .map_err(map_client_request_err)?;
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
            FileHash::Md5(value) => self
                .pan123
                .fast_upload(parent_num, file_name, value, size)
                .await
                .map_err(map_client_request_err)?,
            FileHash::Sha1(value) => self
                .pan123
                .fast_upload_with_sha1(parent_num, file_name, value, size)
                .await
                .map_err(map_client_request_err)?,
        };
        Ok(uploaded.map(|id| id.to_string()))
    }

    async fn download_library_file(&self, file_id: &str, local_path: &str) -> AppResult<()> {
        let file_num = parse_pan123_id(file_id, "file_id")?;
        self.pan123
            .download_file(file_num, local_path)
            .await
            .map_err(map_client_request_err)
    }

    async fn invalidate_dir_cache(&self, dir_id: &str, remote_path: &str) {
        invalidate_dir_cache(&self.dir_cache, dir_id, remote_path).await;
    }
}

#[async_trait::async_trait]
impl MetadataCatalog for TmdbMetadataGateway {
    async fn search_movie(&self, title: &str, year: &str) -> AppResult<Vec<SearchMovieResult>> {
        let key = tmdb_search_cache_key("movie", title, year);
        if let Some(cached) = self.get_cached::<Vec<tmdb::SearchMovieResult>>(&key).await {
            return Ok(cached.into_iter().map(Into::into).collect());
        }

        let results = self
            .tmdb
            .search_movie(title, year)
            .await
            .map_err(map_client_request_err)?;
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

        let detail = self
            .tmdb
            .get_movie_detail(id)
            .await
            .map_err(map_client_request_err)?;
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

        let results = self
            .tmdb
            .search_tv(title, year)
            .await
            .map_err(map_client_request_err)?;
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

        let detail = self
            .tmdb
            .get_tv_detail(id)
            .await
            .map_err(map_client_request_err)?;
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
