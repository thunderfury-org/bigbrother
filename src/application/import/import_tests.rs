use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use super::identify::MediaIdentifyService;
use super::test_support::{InMemoryMediaLibraryRepository, SingleDriveRegistry};
use super::*;
use crate::application::{
    import_local_store::ImportLocalStore,
    library_locks::LibraryLockCoordinator,
    ports::{
        CommitLibraryFileInput, DriveFileUpsert, EpisodeSlotInput, FileStore,
        LibraryFileMetadataInput, LibraryGateway, LibraryMediaUpdate, LibraryMediaUpdateKind,
        LibraryUpdateNotifier, LocalEntry, MediaItemUpsert, MediaLibraryRepository,
        MetadataCatalog, NoopLibraryUpdateNotifier, TitleExtractor,
        library_update::test_support::RecordingLibraryUpdateNotifier,
    },
};
use bigbrother_domain::error::{AppError, AppResult};
use bigbrother_domain::import::{
    LibraryFile, MovieDetail, SearchMovieResult, SearchTvResult, TvDetail,
};
use bigbrother_domain::library::LibraryFileRole;
use bigbrother_domain::media::{MediaType, Title};
use bigbrother_domain::share::{FileHash, RawFile};

pub(crate) struct TestImportService {
    pub transfer: TransferWorkflow,
    pub identify_service: MediaIdentifyService,
    pub metadata_lookup: MetadataLookup,
    pub media_library: Arc<InMemoryMediaLibraryRepository>,
}

impl TestImportService {
    pub fn new(
        library_gateway: impl LibraryGateway + 'static,
        metadata_catalog: impl MetadataCatalog + 'static,
        local_store: ImportLocalStore,
    ) -> Self {
        Self::with_notifier(
            library_gateway,
            metadata_catalog,
            local_store,
            NoopLibraryUpdateNotifier,
        )
    }

    pub fn with_notifier(
        library_gateway: impl LibraryGateway + 'static,
        metadata_catalog: impl MetadataCatalog + 'static,
        local_store: ImportLocalStore,
        notifier: impl LibraryUpdateNotifier + 'static,
    ) -> Self {
        let drive_registry = Arc::new(SingleDriveRegistry::pan123(
            "pan123-main",
            "/remote",
            library_gateway,
        ));
        let media_library = Arc::new(InMemoryMediaLibraryRepository::default());
        Self {
            transfer: TransferWorkflow::new(
                drive_registry,
                media_library.clone(),
                LibraryLockCoordinator::new(),
                local_store,
                std::sync::Arc::new(notifier),
            ),
            identify_service: MediaIdentifyService::new(metadata_catalog, FakeTitleExtractor),
            metadata_lookup: MetadataLookup::default(),
            media_library,
        }
    }

    pub async fn import_from_raw_files(
        &self,
        raw_files: Vec<RawFile>,
    ) -> AppResult<Vec<ImportedMedia>> {
        let media_files = self
            .metadata_lookup
            .build_media_files(raw_files, Vec::new());
        let outcome = self.identify_service.identify(media_files).await?;
        self.transfer
            .import_groups(outcome.groups, outcome.unmatched)
            .await
    }
}

#[derive(Clone, Default)]
struct FakeLibraryGateway {
    state: Arc<Mutex<FakeLibraryState>>,
}

#[derive(Default)]
struct FakeLibraryState {
    dir_ids_by_path: HashMap<String, String>,
    files_by_dir_id: HashMap<String, Vec<LibraryFile>>,
    mkdir_paths: Vec<String>,
    fast_uploads: Vec<(String, String, String, u64)>,
    trashed_file_ids: Vec<Vec<String>>,
    fail_mkdir_path: bool,
    md5_upload_returns_none: bool,
    upload_none_for: HashSet<String>,
    fail_uploads_for: HashSet<String>,
    upload_delay: Duration,
    current_in_flight: usize,
    max_in_flight: usize,
}

#[derive(Clone, Default)]
struct FakeMetadataCatalog;

#[derive(Clone)]
pub(crate) struct FakeTitleExtractor;

#[async_trait::async_trait]
impl TitleExtractor for FakeTitleExtractor {
    async fn extract_title(&self, _description: &str) -> AppResult<Option<Title>> {
        Ok(None)
    }
}

#[derive(Clone)]
struct TempFileStore {
    fail_remove: bool,
}

#[async_trait::async_trait]
impl LibraryGateway for FakeLibraryGateway {
    async fn list_library_files(&self, dir_id: &str) -> AppResult<Vec<LibraryFile>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .files_by_dir_id
            .get(dir_id)
            .cloned()
            .unwrap_or_default())
    }
    async fn get_library_dir_id_by_path(&self, path: &str) -> AppResult<Option<String>> {
        Ok(self
            .state
            .lock()
            .unwrap()
            .dir_ids_by_path
            .get(path)
            .cloned())
    }
    async fn ensure_dir(&self, path: &str) -> AppResult<String> {
        if let Some(id) = self
            .state
            .lock()
            .unwrap()
            .dir_ids_by_path
            .get(path)
            .cloned()
        {
            return Ok(id);
        }
        if self.state.lock().unwrap().fail_mkdir_path {
            return Err(AppError::ExternalService("mkdir path failed".into(), false));
        }
        self.state
            .lock()
            .unwrap()
            .mkdir_paths
            .push(path.to_string());
        Ok("1".to_string())
    }
    async fn trash_library_files(&self, file_ids: &[String]) -> AppResult<()> {
        self.state
            .lock()
            .unwrap()
            .trashed_file_ids
            .push(file_ids.to_vec());
        Ok(())
    }
    async fn upload(
        &self,
        parent_dir_id: &str,
        file_name: &str,
        hash: &FileHash,
        size: u64,
    ) -> AppResult<Option<String>> {
        let (delay, fail) = {
            let mut state = self.state.lock().unwrap();
            if matches!(hash, FileHash::Md5(_)) && state.md5_upload_returns_none {
                return Ok(None);
            }
            if state
                .upload_none_for
                .iter()
                .any(|needle| file_name.contains(needle))
            {
                return Ok(None);
            }
            let fail = state
                .fail_uploads_for
                .iter()
                .any(|needle| file_name.contains(needle));
            state.current_in_flight += 1;
            state.max_in_flight = state.max_in_flight.max(state.current_in_flight);
            (state.upload_delay, fail)
        };
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        let mut state = self.state.lock().unwrap();
        state.current_in_flight -= 1;
        if fail {
            return Err(AppError::ExternalService("upload failed".into(), false));
        }
        state.fast_uploads.push((
            parent_dir_id.to_owned(),
            file_name.to_string(),
            hash.hash_value().to_string(),
            size,
        ));
        Ok(Some("42".to_string()))
    }
    async fn download_library_file(&self, _file_id: &str, _local_path: &str) -> AppResult<()> {
        Ok(())
    }
}

#[async_trait::async_trait]
impl MetadataCatalog for FakeMetadataCatalog {
    async fn search_movie(&self, title: &str, year: &str) -> AppResult<Vec<SearchMovieResult>> {
        if title == "Inception" && year == "2010" {
            Ok(vec![SearchMovieResult {
                id: 27205,
                title: "Inception".into(),
                original_title: "Inception".into(),
                ..Default::default()
            }])
        } else {
            Ok(Vec::new())
        }
    }
    async fn get_movie_detail(&self, id: u32) -> AppResult<Option<MovieDetail>> {
        Ok((id == 27205).then_some(MovieDetail {
            id,
            title: "Inception".into(),
            adult: false,
            genres: Vec::new(),
            original_language: "en".into(),
            original_title: "Inception".into(),
            origin_country: vec!["US".into()],
            release_date: "2010-07-16".into(),
        }))
    }
    async fn search_tv(&self, _title: &str, year: &str) -> AppResult<Vec<SearchTvResult>> {
        if year == "2008" {
            Ok(vec![SearchTvResult {
                id: 1396,
                name: "Breaking Bad".into(),
                original_name: "Breaking Bad".into(),
                ..Default::default()
            }])
        } else {
            Ok(Vec::new())
        }
    }
    async fn get_tv_detail(&self, id: u32) -> AppResult<Option<TvDetail>> {
        Ok((id == 1396).then_some(TvDetail {
            id,
            name: "Breaking Bad".into(),
            first_air_date: "2008-01-20".into(),
            number_of_episodes: 7,
            number_of_seasons: 1,
            origin_country: vec!["US".into()],
            original_language: "en".into(),
            original_name: "Breaking Bad".into(),
            genres: Vec::new(),
            seasons: vec![bigbrother_domain::import::Season {
                id: 1,
                name: "Season 1".into(),
                episode_count: 7,
                season_number: 1,
            }],
        }))
    }
}

#[async_trait::async_trait]
impl FileStore for TempFileStore {
    async fn read_to_string_if_exists(&self, path: &str) -> AppResult<Option<String>> {
        match tokio::fs::read_to_string(path).await {
            Ok(content) => Ok(Some(content)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    async fn metadata_len_if_exists(&self, path: &str) -> AppResult<Option<u64>> {
        match tokio::fs::metadata(path).await {
            Ok(metadata) => Ok(Some(metadata.len())),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    async fn ensure_parent_dir(&self, path: &str) -> AppResult<()> {
        let parent = Path::new(path).parent().unwrap_or_else(|| Path::new("."));
        tokio::fs::create_dir_all(parent).await?;
        Ok(())
    }

    async fn write(&self, path: &str, content: &[u8]) -> AppResult<()> {
        tokio::fs::write(path, content).await?;
        Ok(())
    }

    async fn read_dir(&self, _path: &str) -> AppResult<Vec<LocalEntry>> {
        Ok(Vec::new())
    }

    async fn remove_file(&self, path: &str) -> AppResult<()> {
        tokio::fs::remove_file(path).await?;
        Ok(())
    }

    async fn remove_dir_all(&self, path: &str) -> AppResult<()> {
        tokio::fs::remove_dir_all(path).await?;
        Ok(())
    }

    async fn remove_file_if_exists(&self, path: &str) -> AppResult<()> {
        if self.fail_remove {
            return Err(AppError::Internal("remove local file failed".into()));
        }
        match tokio::fs::remove_file(path).await {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(AppError::Internal(format!(
                "remove local file failed, {err}"
            ))),
        }
    }

    async fn remove_dir_all_if_exists(&self, path: &str) -> AppResult<()> {
        if self.fail_remove {
            return Err(AppError::Internal("remove local dir failed".into()));
        }
        match tokio::fs::remove_dir_all(path).await {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(AppError::Internal(format!(
                "remove local dir failed, {err}"
            ))),
        }
    }
}

static TEMP_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir() -> PathBuf {
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let sequence = TEMP_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "bigbrother-import-test-{}-{suffix}-{sequence}",
        std::process::id()
    ))
}

fn local_store_for(local_dir: &Path) -> ImportLocalStore {
    ImportLocalStore::new(
        TempFileStore { fail_remove: false },
        "/remote".into(),
        local_dir.to_string_lossy().into_owned(),
        "http://localhost/d".into(),
    )
}
fn raw_file(path: &str, hash: &str, size: u64) -> RawFile {
    let path = Path::new(path);
    let parent_path = path
        .parent()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default();

    RawFile {
        id: None,
        source_file_token: None,
        name: name.to_string(),
        hash: FileHash::from(hash),
        size,
        path: parent_path.to_string(),
    }
}

async fn seed_existing_movie(
    service: &TestImportService,
    remote_file_id: &str,
    file_name: &str,
    size: u64,
) {
    let dir_rel = "电影/欧美/Inception (2010) {tmdb-27205}";
    service
        .media_library
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: MediaItemUpsert {
                media_type: MediaType::Movie,
                tmdb_id: 27205,
                title: "Inception".to_owned(),
                original_title: Some("Inception".to_owned()),
                year: Some("2010".to_owned()),
                category: Some("电影".to_owned()),
                subcategory: Some("欧美".to_owned()),
                library_dir_rel_path: dir_rel.to_owned(),
            },
            episode: None,
            drive_file: DriveFileUpsert {
                drive_id: "pan123-main".to_owned(),
                remote_file_id: remote_file_id.to_owned(),
                parent_remote_file_id: Some("77".to_owned()),
                file_name: file_name.to_owned(),
                remote_path: format!("/remote/{dir_rel}/{file_name}"),
                is_dir: false,
                size,
                hash: Some(FileHash::Md5("hash-existing".to_owned())),
                provider_meta_json: None,
            },
            library_file: LibraryFileMetadataInput {
                file_role: LibraryFileRole::Video,
                subtitle_lang: None,
                logical_rel_path: format!("{dir_rel}/{file_name}"),
                file_name: file_name.to_owned(),
                extension: ".mkv".to_owned(),
                resolution: None,
                quality: None,
                video_codec: None,
                audio_codec: None,
                hdr: None,
                release_group: None,
            },
        })
        .await
        .unwrap();
}

async fn seed_existing_tv_episode(
    service: &TestImportService,
    remote_file_id: &str,
    file_name: &str,
    size: u64,
) {
    let dir_rel = "电视剧/欧美/Breaking Bad (2008) {tmdb-1396}";
    let season_rel = format!("{dir_rel}/Season 01");
    service
        .media_library
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: MediaItemUpsert {
                media_type: MediaType::Tv,
                tmdb_id: 1396,
                title: "Breaking Bad".to_owned(),
                original_title: Some("Breaking Bad".to_owned()),
                year: Some("2008".to_owned()),
                category: Some("电视剧".to_owned()),
                subcategory: Some("欧美".to_owned()),
                library_dir_rel_path: dir_rel.to_owned(),
            },
            episode: Some(EpisodeSlotInput {
                season_number: 1,
                season_rel_path: season_rel.clone(),
                episode_number: 1,
                second_episode_number: None,
            }),
            drive_file: DriveFileUpsert {
                drive_id: "pan123-main".to_owned(),
                remote_file_id: remote_file_id.to_owned(),
                parent_remote_file_id: Some("99".to_owned()),
                file_name: file_name.to_owned(),
                remote_path: format!("/remote/{season_rel}/{file_name}"),
                is_dir: false,
                size,
                hash: Some(FileHash::Md5("hash-existing".to_owned())),
                provider_meta_json: None,
            },
            library_file: LibraryFileMetadataInput {
                file_role: LibraryFileRole::Video,
                subtitle_lang: None,
                logical_rel_path: format!("{season_rel}/{file_name}"),
                file_name: file_name.to_owned(),
                extension: ".mkv".to_owned(),
                resolution: None,
                quality: None,
                video_codec: None,
                audio_codec: None,
                hdr: None,
                release_group: None,
            },
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn import_from_raw_files_writes_strm_and_records_upload() {
    let local_dir = unique_temp_dir();
    let gateway = FakeLibraryGateway::default();
    let service = TestImportService::new(
        gateway.clone(),
        FakeMetadataCatalog,
        local_store_for(&local_dir),
    );
    let imported = service
        .import_from_raw_files(vec![raw_file(
            "Inception.2010.1080p.mkv",
            "0123456789abcdef0123456789abcdef",
            1234,
        )])
        .await
        .unwrap();

    assert!(matches!(
        imported.as_slice(),
        [ImportedMedia::Movie {
            title,
            year,
            size,
            has_failed,
            ..
        }] if title == "Inception" && year == "2010" && *size == 1234 && !has_failed
    ));

    {
        let state = gateway.state.lock().unwrap();
        assert_eq!(
            state.mkdir_paths,
            vec!["/remote/电影/欧美/Inception (2010) {tmdb-27205}".to_string()]
        );
        assert_eq!(
            state.fast_uploads,
            vec![(
                "1".to_string(),
                "Inception.2010.1080p.mkv".to_string(),
                "0123456789abcdef0123456789abcdef".to_string(),
                1234
            )]
        );
    }

    let records = service
        .media_library
        .find_media_library_files(MediaType::Movie, 27205, None, None)
        .await
        .unwrap();
    assert_eq!(records.len(), 1);
    let strm_path =
        local_dir.join("电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.1080p.strm");
    let strm_content = fs::read_to_string(&strm_path).unwrap();
    assert_eq!(
        strm_content,
        format!(
            "http://localhost/d/电影/欧美/Inception (2010) {{tmdb-27205}}/Inception.2010.1080p.mkv?media_file_id={}",
            records[0].library_file.id
        )
    );

    let _ = fs::remove_dir_all(local_dir);
}

#[tokio::test]
async fn import_from_raw_files_groups_tv_episodes_and_writes_season_strms() {
    let local_dir = unique_temp_dir();
    let gateway = FakeLibraryGateway::default();
    let service = TestImportService::new(
        gateway.clone(),
        FakeMetadataCatalog,
        local_store_for(&local_dir),
    );
    let imported = service
        .import_from_raw_files(vec![
            raw_file(
                "Breaking Bad (2008) {tmdb-1396}/Season 01/Breaking.Bad.S01E01.1080p.mkv",
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                1001,
            ),
            raw_file(
                "Breaking Bad (2008) {tmdb-1396}/Season 01/Breaking.Bad.S01E02.1080p.mkv",
                "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                1002,
            ),
        ])
        .await
        .unwrap();

    let ImportedMedia::Tv {
        name,
        year,
        season,
        has_failed,
        episodes,
        max_episode_number,
        number_of_episodes,
        missing_episodes,
        total_size,
        ..
    } = imported
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("expected one tv import result"))
    else {
        panic!("expected tv import result");
    };

    assert_eq!(name, "Breaking Bad");
    assert_eq!(year, "2008");
    assert_eq!(season, 1);
    assert!(!has_failed);
    assert_eq!(episodes, vec![1, 2]);
    assert_eq!(max_episode_number, 2);
    assert_eq!(number_of_episodes, 7);
    assert!(missing_episodes.is_empty(), "{missing_episodes:?}");
    assert_eq!(total_size, 2003);

    {
        let state = gateway.state.lock().unwrap();
        assert_eq!(
            state.mkdir_paths,
            vec!["/remote/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01".to_string()]
        );
        let mut uploads = state.fast_uploads.clone();
        uploads.sort_by(|left, right| left.1.cmp(&right.1));
        assert_eq!(
            uploads,
            vec![
                (
                    "1".to_string(),
                    "Breaking Bad.2008.S01E01.1080p.mkv".to_string(),
                    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
                    1001
                ),
                (
                    "1".to_string(),
                    "Breaking Bad.2008.S01E02.1080p.mkv".to_string(),
                    "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
                    1002
                )
            ]
        );
    }

    let ep1_records = service
        .media_library
        .find_media_library_files(MediaType::Tv, 1396, Some(1), Some(1))
        .await
        .unwrap();
    let ep2_records = service
        .media_library
        .find_media_library_files(MediaType::Tv, 1396, Some(1), Some(2))
        .await
        .unwrap();
    assert_eq!(ep1_records.len(), 1);
    assert_eq!(ep2_records.len(), 1);

    let season_dir = local_dir.join("电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01");
    let ep1 = fs::read_to_string(season_dir.join("Breaking Bad.2008.S01E01.1080p.strm")).unwrap();
    let ep2 = fs::read_to_string(season_dir.join("Breaking Bad.2008.S01E02.1080p.strm")).unwrap();
    assert_eq!(
        ep1,
        format!(
            "http://localhost/d/电视剧/欧美/Breaking Bad (2008) {{tmdb-1396}}/Season 01/Breaking Bad.2008.S01E01.1080p.mkv?media_file_id={}",
            ep1_records[0].library_file.id
        )
    );
    assert_eq!(
        ep2,
        format!(
            "http://localhost/d/电视剧/欧美/Breaking Bad (2008) {{tmdb-1396}}/Season 01/Breaking Bad.2008.S01E02.1080p.mkv?media_file_id={}",
            ep2_records[0].library_file.id
        )
    );

    let _ = fs::remove_dir_all(local_dir);
}

#[tokio::test]
async fn import_from_raw_files_transfers_tv_episodes_concurrently() {
    let local_dir = unique_temp_dir();
    let gateway = FakeLibraryGateway::default();
    gateway.state.lock().unwrap().upload_delay = Duration::from_millis(50);
    let service = TestImportService::new(
        gateway.clone(),
        FakeMetadataCatalog,
        local_store_for(&local_dir),
    );

    let imported = service
        .import_from_raw_files(vec![
            raw_file(
                "Breaking Bad (2008) {tmdb-1396}/Season 01/Breaking.Bad.S01E01.1080p.mkv",
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                1001,
            ),
            raw_file(
                "Breaking Bad (2008) {tmdb-1396}/Season 01/Breaking.Bad.S01E02.1080p.mkv",
                "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                1002,
            ),
        ])
        .await
        .unwrap();

    let ImportedMedia::Tv {
        episodes,
        has_failed,
        ..
    } = imported
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("expected one tv import result"))
    else {
        panic!("expected tv import result");
    };
    assert_eq!(episodes, vec![1, 2]);
    assert!(!has_failed);

    let state = gateway.state.lock().unwrap();
    assert!(
        state.max_in_flight >= 2,
        "expected overlapping episode uploads, max_in_flight={}",
        state.max_in_flight
    );
    drop(state);

    let season_dir = local_dir.join("电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01");
    assert!(
        season_dir
            .join("Breaking Bad.2008.S01E01.1080p.strm")
            .exists()
    );
    assert!(
        season_dir
            .join("Breaking Bad.2008.S01E02.1080p.strm")
            .exists()
    );

    let _ = fs::remove_dir_all(local_dir);
}

#[tokio::test]
async fn import_from_raw_files_marks_failed_tv_episode_when_upload_returns_none() {
    let local_dir = unique_temp_dir();
    let gateway = FakeLibraryGateway::default();
    gateway
        .state
        .lock()
        .unwrap()
        .upload_none_for
        .insert("S01E02".to_string());
    let service = TestImportService::new(
        gateway.clone(),
        FakeMetadataCatalog,
        local_store_for(&local_dir),
    );

    let imported = service
        .import_from_raw_files(vec![
            raw_file(
                "Breaking Bad (2008) {tmdb-1396}/Season 01/Breaking.Bad.S01E01.1080p.mkv",
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                1001,
            ),
            raw_file(
                "Breaking Bad (2008) {tmdb-1396}/Season 01/Breaking.Bad.S01E02.1080p.mkv",
                "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                1002,
            ),
        ])
        .await
        .unwrap();

    let ImportedMedia::Tv {
        episodes,
        failed_episodes,
        has_failed,
        total_size,
        ..
    } = imported
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("expected one tv import result"))
    else {
        panic!("expected tv import result");
    };
    assert_eq!(episodes, vec![1]);
    assert_eq!(failed_episodes, vec![2]);
    assert!(has_failed);
    assert_eq!(total_size, 1001);

    let season_dir = local_dir.join("电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01");
    assert!(
        season_dir
            .join("Breaking Bad.2008.S01E01.1080p.strm")
            .exists()
    );
    assert!(
        !season_dir
            .join("Breaking Bad.2008.S01E02.1080p.strm")
            .exists()
    );

    let _ = fs::remove_dir_all(local_dir);
}

#[tokio::test]
async fn import_from_raw_files_finishes_in_flight_tv_episode_when_another_upload_fails() {
    let local_dir = unique_temp_dir();
    let gateway = FakeLibraryGateway::default();
    {
        let mut state = gateway.state.lock().unwrap();
        state.upload_delay = Duration::from_millis(50);
        state.fail_uploads_for.insert("S01E01".to_string());
    }
    let service = TestImportService::new(
        gateway.clone(),
        FakeMetadataCatalog,
        local_store_for(&local_dir),
    );

    let error = service
        .import_from_raw_files(vec![
            raw_file(
                "Breaking Bad (2008) {tmdb-1396}/Season 01/Breaking.Bad.S01E01.1080p.mkv",
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                1001,
            ),
            raw_file(
                "Breaking Bad (2008) {tmdb-1396}/Season 01/Breaking.Bad.S01E02.1080p.mkv",
                "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                1002,
            ),
        ])
        .await
        .unwrap_err();
    assert!(matches!(error, AppError::ExternalService(_, _)));
    assert!(error.to_string().contains("upload failed"));

    let season_dir = local_dir.join("电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01");
    assert!(
        !season_dir
            .join("Breaking Bad.2008.S01E01.1080p.strm")
            .exists()
    );
    assert!(
        season_dir
            .join("Breaking Bad.2008.S01E02.1080p.strm")
            .exists(),
        "in-flight episode should finish after a sibling upload error"
    );

    let _ = fs::remove_dir_all(local_dir);
}

#[tokio::test]
async fn import_from_raw_files_imports_movie() {
    let local_dir = unique_temp_dir();
    let gateway = FakeLibraryGateway::default();
    let service = TestImportService::new(
        gateway.clone(),
        FakeMetadataCatalog,
        local_store_for(&local_dir),
    );
    let imported = service
        .import_from_raw_files(vec![RawFile {
            id: None,
            source_file_token: None,
            name: "Inception.2010.1080p.mkv".into(),
            hash: "fedcba9876543210fedcba9876543210".into(),
            size: 2234,
            path: "Movies".into(),
        }])
        .await
        .unwrap();

    assert!(matches!(
        imported.as_slice(),
        [ImportedMedia::Movie { title, year, size, has_failed, .. }]
            if title == "Inception" && year == "2010" && *size == 2234 && !has_failed
    ));
    let state = gateway.state.lock().unwrap();
    assert_eq!(
        state.mkdir_paths,
        vec!["/remote/电影/欧美/Inception (2010) {tmdb-27205}".to_string()]
    );
    assert_eq!(
        state.fast_uploads,
        vec![(
            "1".to_string(),
            "Inception.2010.1080p.mkv".to_string(),
            "fedcba9876543210fedcba9876543210".to_string(),
            2234
        )]
    );
    drop(state);

    let strm_path =
        local_dir.join("电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.1080p.strm");
    assert!(strm_path.exists());

    let _ = fs::remove_dir_all(local_dir);
}

#[tokio::test]
async fn import_from_raw_files_skips_when_existing_movie_is_not_smaller() {
    let local_dir = unique_temp_dir();
    let gateway = FakeLibraryGateway::default();
    let service = TestImportService::new(
        gateway.clone(),
        FakeMetadataCatalog,
        local_store_for(&local_dir),
    );
    seed_existing_movie(&service, "501", "Inception.2010.2160p.mkv", 4321).await;
    let imported = service
        .import_from_raw_files(vec![raw_file(
            "Inception.2010.1080p.mkv",
            "0123456789abcdef0123456789abcdef",
            1234,
        )])
        .await
        .unwrap();

    assert!(imported.is_empty());

    let state = gateway.state.lock().unwrap();
    assert!(state.mkdir_paths.is_empty());
    assert!(state.fast_uploads.is_empty());
    assert!(state.trashed_file_ids.is_empty());
    drop(state);

    let strm_path =
        local_dir.join("电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.1080p.strm");
    assert!(!strm_path.exists());

    let _ = fs::remove_dir_all(local_dir);
}

#[tokio::test]
async fn import_from_raw_files_overwrites_when_incoming_movie_is_larger() {
    let local_dir = unique_temp_dir();
    let gateway = FakeLibraryGateway::default();
    let movie_path = "/remote/电影/欧美/Inception (2010) {tmdb-27205}".to_string();
    {
        let mut state = gateway.state.lock().unwrap();
        state
            .dir_ids_by_path
            .insert(movie_path.clone(), "77".to_string());
    }

    let old_local_dir = local_dir.join("电影/欧美/Inception (2010) {tmdb-27205}");
    fs::create_dir_all(&old_local_dir).unwrap();
    fs::write(old_local_dir.join("Inception.2010.720p.strm"), "old").unwrap();

    let service = TestImportService::new(
        gateway.clone(),
        FakeMetadataCatalog,
        local_store_for(&local_dir),
    );
    seed_existing_movie(&service, "601", "Inception.2010.720p.mkv", 900).await;
    let imported = service
        .import_from_raw_files(vec![raw_file(
            "Inception.2010.1080p.mkv",
            "0123456789abcdef0123456789abcdef",
            1234,
        )])
        .await
        .unwrap();

    assert!(matches!(
        imported.as_slice(),
        [ImportedMedia::Movie {
            title,
            year,
            size,
            has_failed,
            ..
        }] if title == "Inception" && year == "2010" && *size == 1234 && !has_failed
    ));

    let state = gateway.state.lock().unwrap();
    assert!(state.mkdir_paths.is_empty());
    assert_eq!(
        state.fast_uploads,
        vec![(
            "77".to_string(),
            "Inception.2010.1080p.mkv".to_string(),
            "0123456789abcdef0123456789abcdef".to_string(),
            1234
        )]
    );
    assert_eq!(state.trashed_file_ids, vec![vec!["601".to_string()]]);
    drop(state);

    assert!(!old_local_dir.join("Inception.2010.720p.strm").exists());
    assert!(old_local_dir.join("Inception.2010.1080p.strm").exists());

    let _ = fs::remove_dir_all(local_dir);
}

#[tokio::test]
async fn import_from_raw_files_skips_existing_tv_episode_when_existing_is_not_smaller() {
    let local_dir = unique_temp_dir();
    let gateway = FakeLibraryGateway::default();
    let service = TestImportService::new(
        gateway.clone(),
        FakeMetadataCatalog,
        local_store_for(&local_dir),
    );
    seed_existing_tv_episode(&service, "701", "Breaking Bad.2008.S01E01.2160p.mkv", 2001).await;
    let imported = service
        .import_from_raw_files(vec![raw_file(
            "Breaking.Bad.2008.S01E01.1080p.mkv",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            1001,
        )])
        .await
        .unwrap();

    assert!(matches!(
        imported.as_slice(),
        [ImportedMedia::Tv {
            season,
            episodes,
            total_size,
            has_failed,
            ..
        }] if *season == 1 && episodes.is_empty() && *total_size == 0 && !has_failed
    ));

    let state = gateway.state.lock().unwrap();
    assert!(state.mkdir_paths.is_empty());
    assert!(state.fast_uploads.is_empty());
    assert!(state.trashed_file_ids.is_empty());
    drop(state);

    let season_dir = local_dir.join("电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01");
    assert!(
        !season_dir
            .join("Breaking Bad.2008.S01E01.1080p.strm")
            .exists()
    );

    let _ = fs::remove_dir_all(local_dir);
}

#[tokio::test]
async fn import_from_raw_files_overwrites_existing_tv_episode_when_incoming_is_larger() {
    let local_dir = unique_temp_dir();
    let gateway = FakeLibraryGateway::default();
    let season_path = "/remote/电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01".to_string();
    {
        let mut state = gateway.state.lock().unwrap();
        state.dir_ids_by_path.insert(season_path, "99".to_string());
    }

    let old_local_dir = local_dir.join("电视剧/欧美/Breaking Bad (2008) {tmdb-1396}/Season 01");
    fs::create_dir_all(&old_local_dir).unwrap();
    fs::write(
        old_local_dir.join("Breaking Bad.2008.S01E01.720p.strm"),
        "old",
    )
    .unwrap();

    let service = TestImportService::new(
        gateway.clone(),
        FakeMetadataCatalog,
        local_store_for(&local_dir),
    );
    seed_existing_tv_episode(&service, "801", "Breaking Bad.2008.S01E01.720p.mkv", 900).await;
    let imported = service
        .import_from_raw_files(vec![raw_file(
            "Breaking.Bad.2008.S01E01.1080p.mkv",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            1001,
        )])
        .await
        .unwrap();

    assert!(matches!(
        imported.as_slice(),
        [ImportedMedia::Tv {
            season,
            episodes,
            total_size,
            has_failed,
            ..
        }] if *season == 1 && episodes == &vec![1] && *total_size == 1001 && !has_failed
    ));

    let state = gateway.state.lock().unwrap();
    assert!(state.mkdir_paths.is_empty());
    assert_eq!(
        state.fast_uploads,
        vec![(
            "99".to_string(),
            "Breaking Bad.2008.S01E01.1080p.mkv".to_string(),
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
            1001
        )]
    );
    assert_eq!(state.trashed_file_ids, vec![vec!["801".to_string()]]);
    drop(state);

    assert!(
        !old_local_dir
            .join("Breaking Bad.2008.S01E01.720p.strm")
            .exists()
    );
    assert!(
        old_local_dir
            .join("Breaking Bad.2008.S01E01.1080p.strm")
            .exists()
    );

    let _ = fs::remove_dir_all(local_dir);
}

#[tokio::test]
async fn import_from_raw_files_returns_error_when_library_dir_creation_fails() {
    let local_dir = unique_temp_dir();
    let gateway = FakeLibraryGateway::default();
    gateway.state.lock().unwrap().fail_mkdir_path = true;
    let service = TestImportService::new(gateway, FakeMetadataCatalog, local_store_for(&local_dir));
    let error = service
        .import_from_raw_files(vec![raw_file(
            "Inception.2010.1080p.mkv",
            "0123456789abcdef0123456789abcdef",
            1234,
        )])
        .await
        .unwrap_err();

    assert!(matches!(
        error,
        bigbrother_domain::error::AppError::ExternalService(_, _)
    ));
    assert!(error.to_string().contains("mkdir path failed"));

    let _ = fs::remove_dir_all(local_dir);
}

#[tokio::test]
async fn import_from_raw_files_marks_movie_failed_when_upload_returns_none() {
    let local_dir = unique_temp_dir();
    let gateway = FakeLibraryGateway::default();
    gateway.state.lock().unwrap().md5_upload_returns_none = true;
    let service = TestImportService::new(
        gateway.clone(),
        FakeMetadataCatalog,
        local_store_for(&local_dir),
    );
    let imported = service
        .import_from_raw_files(vec![raw_file(
            "Inception.2010.1080p.mkv",
            "0123456789abcdef0123456789abcdef",
            1234,
        )])
        .await
        .unwrap();

    assert!(matches!(
        imported.as_slice(),
        [ImportedMedia::Movie {
            title,
            year,
            size,
            has_failed,
            ..
        }] if title == "Inception" && year == "2010" && *size == 1234 && *has_failed
    ));

    let state = gateway.state.lock().unwrap();
    assert_eq!(state.fast_uploads.len(), 0);
    drop(state);

    let strm_path =
        local_dir.join("电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.1080p.strm");
    assert!(!strm_path.exists());

    let _ = fs::remove_dir_all(local_dir);
}

#[tokio::test]
async fn import_from_raw_files_returns_error_when_local_cleanup_fails_on_overwrite() {
    let local_dir = unique_temp_dir();
    let gateway = FakeLibraryGateway::default();
    let movie_path = "/remote/电影/欧美/Inception (2010) {tmdb-27205}".to_string();
    {
        let mut state = gateway.state.lock().unwrap();
        state.dir_ids_by_path.insert(movie_path, "77".to_string());
    }

    let old_local_dir = local_dir.join("电影/欧美/Inception (2010) {tmdb-27205}");
    fs::create_dir_all(&old_local_dir).unwrap();
    fs::write(old_local_dir.join("Inception.2010.720p.strm"), "old").unwrap();

    let local_store = ImportLocalStore::new(
        TempFileStore { fail_remove: true },
        "/remote".into(),
        local_dir.to_string_lossy().into_owned(),
        "http://localhost/d".into(),
    );
    let service = TestImportService::new(gateway, FakeMetadataCatalog, local_store);
    seed_existing_movie(&service, "601", "Inception.2010.720p.mkv", 900).await;
    let error = service
        .import_from_raw_files(vec![raw_file(
            "Inception.2010.1080p.mkv",
            "0123456789abcdef0123456789abcdef",
            1234,
        )])
        .await
        .unwrap_err();

    assert!(matches!(
        error,
        bigbrother_domain::error::AppError::Internal(_)
    ));
    assert!(error.to_string().contains("remove local file failed"));

    let _ = fs::remove_dir_all(local_dir);
}

#[tokio::test]
async fn import_notifies_created_strm_and_subtitle() {
    let local_dir = unique_temp_dir();
    let notifier = RecordingLibraryUpdateNotifier::default();
    let service = TestImportService::with_notifier(
        FakeLibraryGateway::default(),
        FakeMetadataCatalog,
        local_store_for(&local_dir),
        notifier.clone(),
    );
    service
        .import_from_raw_files(vec![
            raw_file(
                "Inception.2010.1080p.mkv",
                "0123456789abcdef0123456789abcdef",
                1234,
            ),
            raw_file(
                "Inception.2010.1080p.zh.srt",
                "fedcba9876543210fedcba9876543210",
                12,
            ),
        ])
        .await
        .unwrap();

    let movie_dir = local_dir.join("电影/欧美/Inception (2010) {tmdb-27205}");
    assert_eq!(
        notifier.batches(),
        vec![vec![
            LibraryMediaUpdate {
                path: movie_dir
                    .join("Inception.2010.1080p.zh.srt")
                    .to_string_lossy()
                    .into_owned(),
                kind: LibraryMediaUpdateKind::Created,
            },
            LibraryMediaUpdate {
                path: movie_dir
                    .join("Inception.2010.1080p.strm")
                    .to_string_lossy()
                    .into_owned(),
                kind: LibraryMediaUpdateKind::Created,
            },
        ]]
    );

    let _ = fs::remove_dir_all(local_dir);
}

#[tokio::test]
async fn import_notifies_created_and_deleted_when_replacing_movie() {
    let local_dir = unique_temp_dir();
    let gateway = FakeLibraryGateway::default();
    let movie_path = "/remote/电影/欧美/Inception (2010) {tmdb-27205}".to_string();
    {
        let mut state = gateway.state.lock().unwrap();
        state
            .dir_ids_by_path
            .insert(movie_path.clone(), "77".to_string());
    }

    let old_local_dir = local_dir.join("电影/欧美/Inception (2010) {tmdb-27205}");
    fs::create_dir_all(&old_local_dir).unwrap();
    fs::write(old_local_dir.join("Inception.2010.720p.strm"), "old").unwrap();

    let notifier = RecordingLibraryUpdateNotifier::default();
    let service = TestImportService::with_notifier(
        gateway,
        FakeMetadataCatalog,
        local_store_for(&local_dir),
        notifier.clone(),
    );
    seed_existing_movie(&service, "601", "Inception.2010.720p.mkv", 900).await;
    service
        .import_from_raw_files(vec![raw_file(
            "Inception.2010.1080p.mkv",
            "0123456789abcdef0123456789abcdef",
            1234,
        )])
        .await
        .unwrap();

    assert_eq!(
        notifier.flat_updates(),
        vec![
            LibraryMediaUpdate {
                path: old_local_dir
                    .join("Inception.2010.1080p.strm")
                    .to_string_lossy()
                    .into_owned(),
                kind: LibraryMediaUpdateKind::Created,
            },
            LibraryMediaUpdate {
                path: old_local_dir
                    .join("Inception.2010.720p.strm")
                    .to_string_lossy()
                    .into_owned(),
                kind: LibraryMediaUpdateKind::Deleted,
            },
        ]
    );

    let _ = fs::remove_dir_all(local_dir);
}

#[tokio::test]
async fn import_skips_notify_when_existing_movie_is_kept() {
    let local_dir = unique_temp_dir();
    let gateway = FakeLibraryGateway::default();
    let notifier = RecordingLibraryUpdateNotifier::default();
    let service = TestImportService::with_notifier(
        gateway,
        FakeMetadataCatalog,
        local_store_for(&local_dir),
        notifier.clone(),
    );
    seed_existing_movie(&service, "501", "Inception.2010.2160p.mkv", 4321).await;
    let imported = service
        .import_from_raw_files(vec![raw_file(
            "Inception.2010.1080p.mkv",
            "0123456789abcdef0123456789abcdef",
            1234,
        )])
        .await
        .unwrap();

    assert!(imported.is_empty());
    assert!(notifier.batches().is_empty());

    let _ = fs::remove_dir_all(local_dir);
}

#[tokio::test]
async fn import_succeeds_when_library_notify_fails() {
    let local_dir = unique_temp_dir();
    let notifier = RecordingLibraryUpdateNotifier::failing();
    let service = TestImportService::with_notifier(
        FakeLibraryGateway::default(),
        FakeMetadataCatalog,
        local_store_for(&local_dir),
        notifier.clone(),
    );
    let imported = service
        .import_from_raw_files(vec![raw_file(
            "Inception.2010.1080p.mkv",
            "0123456789abcdef0123456789abcdef",
            1234,
        )])
        .await
        .unwrap();

    assert_eq!(imported.len(), 1);
    assert_eq!(notifier.flat_updates().len(), 1);

    let _ = fs::remove_dir_all(local_dir);
}

#[tokio::test]
async fn import_pan115_share_routes_cookie_gated_and_persists_provider_meta_json() {
    use crate::application::ports::{
        DriveRegistry, RegisteredDrive, ShareSaveFileRequest, TransferSavedFile,
    };
    use bigbrother_domain::drive::DriveProviderKind;

    #[derive(Clone)]
    struct StubShareGateway {
        cookie_ready: bool,
        save_calls: Arc<Mutex<Vec<ShareSaveFileRequest>>>,
        upload_calls: Arc<Mutex<Vec<String>>>,
        dir_ids: Arc<Mutex<HashMap<String, String>>>,
    }

    impl StubShareGateway {
        fn new(cookie_ready: bool) -> Self {
            Self {
                cookie_ready,
                save_calls: Arc::new(Mutex::new(Vec::new())),
                upload_calls: Arc::new(Mutex::new(Vec::new())),
                dir_ids: Arc::new(Mutex::new(HashMap::new())),
            }
        }
    }

    #[async_trait::async_trait]
    impl LibraryGateway for StubShareGateway {
        async fn list_library_files(&self, _dir_id: &str) -> AppResult<Vec<LibraryFile>> {
            Ok(Vec::new())
        }
        async fn get_library_dir_id_by_path(&self, path: &str) -> AppResult<Option<String>> {
            Ok(self.dir_ids.lock().unwrap().get(path).cloned())
        }
        async fn ensure_dir(&self, path: &str) -> AppResult<String> {
            let mut dirs = self.dir_ids.lock().unwrap();
            let next = (dirs.len() + 10).to_string();
            Ok(dirs.entry(path.to_owned()).or_insert(next).clone())
        }
        async fn trash_library_files(&self, _file_ids: &[String]) -> AppResult<()> {
            Ok(())
        }
        async fn upload(
            &self,
            _parent_dir_id: &str,
            file_name: &str,
            _hash: &FileHash,
            _size: u64,
        ) -> AppResult<Option<String>> {
            self.upload_calls.lock().unwrap().push(file_name.to_owned());
            Ok(Some("123-up-1".to_owned()))
        }
        async fn save_from_share_with_meta(
            &self,
            request: &ShareSaveFileRequest,
        ) -> AppResult<Option<TransferSavedFile>> {
            self.save_calls.lock().unwrap().push(request.clone());
            Ok(Some(TransferSavedFile {
                remote_file_id: "115-fid-1".to_owned(),
                provider_meta_json: Some(r#"{"pickcode":"pc115meta"}"#.to_owned()),
            }))
        }
        fn is_share_save_ready(&self) -> bool {
            self.cookie_ready
        }
        async fn download_library_file(&self, _file_id: &str, _local_path: &str) -> AppResult<()> {
            Ok(())
        }
    }

    struct MultiDriveRegistry {
        drives: Vec<RegisteredDrive>,
    }

    impl DriveRegistry for MultiDriveRegistry {
        fn list_enabled_drives(&self) -> Vec<RegisteredDrive> {
            self.drives.clone()
        }
        fn get_drive(&self, drive_id: &str) -> Option<RegisteredDrive> {
            self.drives.iter().find(|d| d.drive_id == drive_id).cloned()
        }
    }

    let route = ImportRouteContext::for_share(
        DriveProviderKind::Pan115,
        "https://115cdn.com/s/sw123?password=abcd",
    );
    let sha1_raw = vec![RawFile {
        id: Some("777".into()),
        source_file_token: None,
        name: "Inception.2010.1080p.mkv".into(),
        hash: FileHash::Sha1("0123456789abcdef0123456789abcdef01234567".into()),
        size: 1234,
        path: String::new(),
    }];

    // 1. Pan115 without cookie + Quark (does not support Sha1) -> explicit error
    let local_dir = unique_temp_dir();
    let gw115_nocookie = StubShareGateway::new(false);
    let gw_quark = StubShareGateway::new(true);
    let workflow_nocookie = TransferWorkflow::new(
        Arc::new(MultiDriveRegistry {
            drives: vec![
                RegisteredDrive {
                    drive_id: "pan115-main".into(),
                    name: "115".into(),
                    provider: DriveProviderKind::Pan115,
                    priority: 100,
                    remote_path: "/115lib".into(),
                    capabilities: DriveProviderKind::Pan115.capabilities(),
                    gateway: Arc::new(gw115_nocookie.clone()),
                },
                RegisteredDrive {
                    drive_id: "quark-main".into(),
                    name: "Quark".into(),
                    provider: DriveProviderKind::Quark,
                    priority: 50,
                    remote_path: "/quarklib".into(),
                    capabilities: DriveProviderKind::Quark.capabilities(),
                    gateway: Arc::new(gw_quark.clone()),
                },
            ],
        }),
        Arc::new(InMemoryMediaLibraryRepository::default()),
        LibraryLockCoordinator::new(),
        local_store_for(&local_dir),
        Arc::new(NoopLibraryUpdateNotifier),
    );
    let identify = MediaIdentifyService::new(FakeMetadataCatalog, FakeTitleExtractor);
    let lookup = MetadataLookup::default();
    let outcome = identify
        .identify(lookup.build_media_files(sha1_raw.clone(), Vec::new()))
        .await
        .unwrap();
    let err = workflow_nocookie
        .import_groups_with_route(outcome.groups, outcome.unmatched, route.clone())
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::InvalidParameter(_)));
    assert!(err.to_string().contains("Cookie"));
    assert!(gw115_nocookie.save_calls.lock().unwrap().is_empty());
    let _ = fs::remove_dir_all(&local_dir);

    // 2. Pan115 without cookie + MD5 source + Pan123 enabled -> skips Pan115 and falls back to Pan123 upload
    let local_dir = unique_temp_dir();
    let gw115_nocookie2 = StubShareGateway::new(false);
    let gw123_fallback = StubShareGateway::new(true);
    let repo2 = Arc::new(InMemoryMediaLibraryRepository::default());
    let workflow_fallback = TransferWorkflow::new(
        Arc::new(MultiDriveRegistry {
            drives: vec![
                RegisteredDrive {
                    drive_id: "pan115-main".into(),
                    name: "115".into(),
                    provider: DriveProviderKind::Pan115,
                    priority: 100,
                    remote_path: "/115lib".into(),
                    capabilities: DriveProviderKind::Pan115.capabilities(),
                    gateway: Arc::new(gw115_nocookie2.clone()),
                },
                RegisteredDrive {
                    drive_id: "pan123-main".into(),
                    name: "123".into(),
                    provider: DriveProviderKind::Pan123,
                    priority: 50,
                    remote_path: "/123lib".into(),
                    capabilities: DriveProviderKind::Pan123.capabilities(),
                    gateway: Arc::new(gw123_fallback.clone()),
                },
            ],
        }),
        repo2.clone(),
        LibraryLockCoordinator::new(),
        local_store_for(&local_dir),
        Arc::new(NoopLibraryUpdateNotifier),
    );
    let md5_raw = vec![raw_file(
        "Inception.2010.1080p.mkv",
        "0123456789abcdef0123456789abcdef",
        1234,
    )];
    let outcome = identify
        .identify(lookup.build_media_files(md5_raw, Vec::new()))
        .await
        .unwrap();
    let res2 = workflow_fallback
        .import_groups_with_route(outcome.groups, outcome.unmatched, route.clone())
        .await
        .unwrap();
    assert_eq!(res2.len(), 1);
    assert!(gw115_nocookie2.save_calls.lock().unwrap().is_empty());
    assert_eq!(gw123_fallback.upload_calls.lock().unwrap().len(), 1);
    let _ = fs::remove_dir_all(&local_dir);

    // 3. Pan115 with cookie -> executes ShareSave and commits provider_meta_json
    let local_dir = unique_temp_dir();
    let gw115_ready = StubShareGateway::new(true);
    let repo3 = Arc::new(InMemoryMediaLibraryRepository::default());
    let workflow_ready = TransferWorkflow::new(
        Arc::new(MultiDriveRegistry {
            drives: vec![RegisteredDrive {
                drive_id: "pan115-main".into(),
                name: "115".into(),
                provider: DriveProviderKind::Pan115,
                priority: 100,
                remote_path: "/115lib".into(),
                capabilities: DriveProviderKind::Pan115.capabilities(),
                gateway: Arc::new(gw115_ready.clone()),
            }],
        }),
        repo3.clone(),
        LibraryLockCoordinator::new(),
        local_store_for(&local_dir),
        Arc::new(NoopLibraryUpdateNotifier),
    );
    let outcome = identify
        .identify(lookup.build_media_files(sha1_raw, Vec::new()))
        .await
        .unwrap();
    let res3 = workflow_ready
        .import_groups_with_route(outcome.groups, outcome.unmatched, route)
        .await
        .unwrap();
    assert_eq!(res3.len(), 1);
    assert_eq!(gw115_ready.save_calls.lock().unwrap().len(), 1);
    let files = repo3
        .list_drive_files_by_drive("pan115-main")
        .await
        .unwrap();
    let video_file = files.iter().find(|f| !f.is_dir).unwrap();
    assert_eq!(
        video_file.provider_meta_json.as_deref(),
        Some(r#"{"pickcode":"pc115meta"}"#)
    );
    let _ = fs::remove_dir_all(&local_dir);
}
