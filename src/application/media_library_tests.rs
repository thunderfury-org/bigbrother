use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;

use super::*;
use crate::{
    application::ports::{
        CommitLibraryFileInput, DownloadUrlCache, DownloadUrlRequest, DownloadUrlSource,
        DriveFileUpsert, DriveRegistry, EpisodeSlotInput, LibraryFileMetadataInput, LibraryGateway,
        MediaItemUpsert, MediaLibraryRepository, RegisteredDrive, ShadowedDriveFileLink,
        media_library::test_support::InMemoryMediaLibraryRepo,
    },
    domain::{drive::DriveProviderKind, import::LibraryFile, share::FileHash},
};

#[derive(Clone, Default)]
struct DummyGateway;

#[async_trait]
impl LibraryGateway for DummyGateway {
    async fn list_library_files(&self, _dir_id: &str) -> AppResult<Vec<LibraryFile>> {
        Ok(Vec::new())
    }
    async fn get_library_dir_id_by_path(&self, _path: &str) -> AppResult<Option<String>> {
        Ok(None)
    }
    async fn ensure_dir(&self, _path: &str) -> AppResult<String> {
        Ok(String::new())
    }
    async fn trash_library_files(&self, _file_ids: &[String]) -> AppResult<()> {
        Ok(())
    }
    async fn upload(
        &self,
        _parent_dir_id: &str,
        _file_name: &str,
        _hash: &FileHash,
        _size: u64,
    ) -> AppResult<Option<String>> {
        Ok(None)
    }
    async fn download_library_file(&self, _file_id: &str, _local_path: &str) -> AppResult<()> {
        Ok(())
    }
}

#[derive(Clone, Default)]
struct TestDriveRegistry {
    drives: Arc<Mutex<Vec<RegisteredDrive>>>,
}

impl TestDriveRegistry {
    fn with_drives(drives: Vec<RegisteredDrive>) -> Self {
        Self {
            drives: Arc::new(Mutex::new(drives)),
        }
    }
}

impl DriveRegistry for TestDriveRegistry {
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
struct MemoryUrlCache(Arc<Mutex<HashMap<String, String>>>);

#[async_trait]
impl DownloadUrlCache for MemoryUrlCache {
    async fn get_download_url(&self, key: &str) -> AppResult<Option<String>> {
        Ok(self.0.lock().unwrap().get(key).cloned())
    }
    async fn set_download_url(&self, key: &str, url: &str, _ttl: Duration) -> AppResult<()> {
        self.0
            .lock()
            .unwrap()
            .insert(key.to_owned(), url.to_owned());
        Ok(())
    }
}

#[derive(Clone, Default)]
struct RecordingUrlSource {
    requests: Arc<Mutex<Vec<DownloadUrlRequest>>>,
    response: Arc<Mutex<Option<AppResult<String>>>>,
}

#[async_trait]
impl DownloadUrlSource for RecordingUrlSource {
    async fn get_download_url(&self, request: &DownloadUrlRequest) -> AppResult<String> {
        self.requests.lock().unwrap().push(request.clone());
        self.response
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| Ok("https://cdn.example.com/file.mkv?t=1700000&k=secret".to_owned()))
    }
}

fn reg_drive(
    drive_id: &str,
    name: &str,
    provider: DriveProviderKind,
    root: &str,
    priority: i32,
) -> RegisteredDrive {
    RegisteredDrive {
        drive_id: drive_id.to_owned(),
        name: name.to_owned(),
        provider,
        priority,
        remote_path: root.to_owned(),
        capabilities: provider.capabilities(),
        gateway: Arc::new(DummyGateway),
    }
}

#[tokio::test]
async fn catalog_filters_sorts_paginates_and_detail_maps_shadowed_and_orphans() {
    let repo = InMemoryMediaLibraryRepo::default();
    let registry = Arc::new(TestDriveRegistry::with_drives(vec![
        reg_drive(
            "pan115-main",
            "115 主盘",
            DriveProviderKind::Pan115,
            "/Emby",
            100,
        ),
        reg_drive(
            "pan123-bak",
            "123 备盘",
            DriveProviderKind::Pan123,
            "/Media",
            50,
        ),
    ]));

    // 1. Movie with shadowed + orphan
    let movie = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: MediaItemUpsert {
                media_type: MediaType::Movie,
                tmdb_id: 27205,
                title: "盗梦空间".into(),
                original_title: Some("Inception".into()),
                year: Some("2010".into()),
                category: Some("电影".into()),
                subcategory: Some("欧美".into()),
                library_dir_rel_path: "电影/欧美/盗梦空间 (2010) {tmdb-27205}".into(),
            },
            episode: None,
            drive_file: DriveFileUpsert {
                drive_id: "pan115-main".into(),
                remote_file_id: "f-m-1".into(),
                parent_remote_file_id: None,
                file_name: "Inception.2010.2160p.WEB-DL.H265.HDR.mkv".into(),
                remote_path: "/Emby/电影/欧美/盗梦空间 (2010) {tmdb-27205}/Inception.2010.2160p.WEB-DL.H265.HDR.mkv".into(),
                is_dir: false,
                size: 12_000_000,
                hash: None,
                provider_meta_json: None,
            },
            library_file: LibraryFileMetadataInput {
                file_role: LibraryFileRole::Video,
                subtitle_lang: None,
                logical_rel_path: "电影/欧美/盗梦空间 (2010) {tmdb-27205}/Inception.2010.2160p.WEB-DL.H265.HDR.mkv".into(),
                file_name: "Inception.2010.2160p.WEB-DL.H265.HDR.mkv".into(),
                extension: "mkv".into(),
                resolution: Some("2160p".into()),
                quality: Some("WEB-DL".into()),
                video_codec: Some("H265".into()),
                audio_codec: Some("DDP5.1".into()),
                hdr: Some("HDR10".into()),
                release_group: Some("CTRL".into()),
            },
        })
        .await
        .unwrap();

    // 2. TV show on pan123-bak
    let tv = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: MediaItemUpsert {
                media_type: MediaType::Tv,
                tmdb_id: 1396,
                title: "绝命毒师".into(),
                original_title: Some("Breaking Bad".into()),
                year: Some("2008".into()),
                category: Some("电视剧".into()),
                subcategory: Some("欧美".into()),
                library_dir_rel_path: "电视剧/欧美/绝命毒师 (2008) {tmdb-1396}".into(),
            },
            episode: Some(EpisodeSlotInput {
                season_number: 1,
                season_rel_path: "电视剧/欧美/绝命毒师 (2008) {tmdb-1396}/Season 01".into(),
                episode_number: 1,
                second_episode_number: None,
            }),
            drive_file: DriveFileUpsert {
                drive_id: "pan123-bak".into(),
                remote_file_id: "f-tv-1".into(),
                parent_remote_file_id: None,
                file_name: "S01E01.1080p.mkv".into(),
                remote_path:
                    "/Media/电视剧/欧美/绝命毒师 (2008) {tmdb-1396}/Season 01/S01E01.1080p.mkv"
                        .into(),
                is_dir: false,
                size: 2_000_000,
                hash: None,
                provider_meta_json: None,
            },
            library_file: LibraryFileMetadataInput {
                file_role: LibraryFileRole::Video,
                subtitle_lang: None,
                logical_rel_path:
                    "电视剧/欧美/绝命毒师 (2008) {tmdb-1396}/Season 01/S01E01.1080p.mkv".into(),
                file_name: "S01E01.1080p.mkv".into(),
                extension: "mkv".into(),
                resolution: Some("1080p".into()),
                quality: Some("WEB-DL".into()),
                video_codec: Some("H264".into()),
                audio_codec: None,
                hdr: None,
                release_group: None,
            },
        })
        .await
        .unwrap();

    // Seed shadowed duplicate for Inception on pan123-bak, plus two orphans (one for Inception, one detached)
    repo.reconcile_drive_inventory(
        "pan123-bak",
        &[
            DriveFileUpsert {
                drive_id: "pan123-bak".into(),
                remote_file_id: "f-tv-1".into(),
                parent_remote_file_id: None,
                file_name: "S01E01.1080p.mkv".into(),
                remote_path:
                    "/Media/电视剧/欧美/绝命毒师 (2008) {tmdb-1396}/Season 01/S01E01.1080p.mkv"
                        .into(),
                is_dir: false,
                size: 2_000_000,
                hash: None,
                provider_meta_json: None,
            },
            DriveFileUpsert {
                drive_id: "pan123-bak".into(),
                remote_file_id: "shadow-m-1".into(),
                parent_remote_file_id: None,
                file_name: "Inception.2010.1080p.mkv".into(),
                remote_path:
                    "/Media/电影/欧美/盗梦空间 (2010) {tmdb-27205}/Inception.2010.1080p.mkv".into(),
                is_dir: false,
                size: 4_000_000,
                hash: None,
                provider_meta_json: None,
            },
            DriveFileUpsert {
                drive_id: "pan123-bak".into(),
                remote_file_id: "orphan-m-1".into(),
                parent_remote_file_id: None,
                file_name: "Inception.2010.720p.mkv".into(),
                remote_path:
                    "/Media/电影/欧美/盗梦空间 (2010) {tmdb-27205}/Inception.2010.720p.mkv".into(),
                is_dir: false,
                size: 1_000_000,
                hash: None,
                provider_meta_json: None,
            },
            DriveFileUpsert {
                drive_id: "pan123-bak".into(),
                remote_file_id: "orphan-detached".into(),
                parent_remote_file_id: None,
                file_name: "Ghost.2020.mkv".into(),
                remote_path: "/Media/电影/欧美/Ghost (2020) {tmdb-99999}/Ghost.2020.mkv".into(),
                is_dir: false,
                size: 500_000,
                hash: None,
                provider_meta_json: None,
            },
        ],
        1,
    )
    .await
    .unwrap();
    let shadow_df = repo
        .find_drive_files_by_remote_id("shadow-m-1")
        .await
        .unwrap()
        .pop()
        .unwrap();
    repo.sync_drive_file_anomaly_links(
        &[ShadowedDriveFileLink {
            drive_file_id: shadow_df.id,
            shadowed_by_library_file_id: movie.record.library_file.id,
            media_item_id: movie.record.media_item.id,
        }],
        &[],
    )
    .await
    .unwrap();
    for rid in ["orphan-m-1", "orphan-detached"] {
        let df = repo
            .find_drive_files_by_remote_id(rid)
            .await
            .unwrap()
            .pop()
            .unwrap();
        repo.mark_drive_file_orphaned(df.id, "remote trash timeout")
            .await
            .unwrap();
    }

    let svc = MediaLibraryWorkbenchService::new(Arc::new(repo), registry.clone(), None, "/strm");

    // Query full catalog
    let all = svc
        .query_catalog(&CatalogQuery {
            page: 1,
            page_size: 1,
            sort: CatalogSort::SizeDesc,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(all.total, 2);
    assert_eq!(all.total_pages, 2);
    assert_eq!(all.categories, vec!["电影", "电视剧"]);
    assert_eq!(all.summary.shadowed_file_count, 1);
    assert_eq!(all.summary.orphaned_file_count, 2);
    assert_eq!(all.items[0].tmdb_id, 27205);
    assert_eq!(all.items[0].shadowed_count, 1);
    assert_eq!(all.items[0].orphaned_count, 1);

    // Filter by anomaly = Shadowed & drive_id
    let shadowed_only = svc
        .query_catalog(&CatalogQuery {
            anomaly: CatalogAnomalyFilter::Shadowed,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(shadowed_only.total, 1);
    assert_eq!(
        shadowed_only.items[0].media_item_id,
        movie.record.media_item.id
    );

    let tv_filtered = svc
        .query_catalog(&CatalogQuery {
            keyword: Some("1396".into()),
            media_type: Some(MediaType::Tv),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(tv_filtered.total, 1);
    assert_eq!(tv_filtered.items[0].media_item_id, tv.record.media_item.id);

    // Detail view checks
    let detail = svc
        .get_item_detail(movie.record.media_item.id, "https://stream.example/d")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(detail.movie_files.len(), 1);
    assert_eq!(
        detail.movie_files[0].strm_rel_path,
        "电影/欧美/盗梦空间 (2010) {tmdb-27205}/Inception.2010.2160p.WEB-DL.H265.HDR.strm"
    );
    assert_eq!(
        detail.movie_files[0].playback_url.as_deref(),
        Some(
            format!(
                "https://stream.example/d/电影/欧美/盗梦空间 (2010) {{tmdb-27205}}/Inception.2010.2160p.WEB-DL.H265.HDR.mkv?media_file_id={}",
                movie.record.library_file.id
            )
            .as_str()
        )
    );
    assert_eq!(detail.movie_files[0].shadowed_files.len(), 1);
    assert_eq!(
        detail.movie_files[0].shadowed_files[0].drive_id,
        "pan123-bak"
    );
    assert_eq!(detail.orphaned_files.len(), 1);
    assert_eq!(detail.orphaned_files[0].remote_file_id, "orphan-m-1");

    // Global anomalies includes both attached and detached orphans
    let anomalies = svc.list_anomalies().await.unwrap();
    assert_eq!(anomalies.shadowed_files.len(), 1);
    assert_eq!(anomalies.orphaned_files.len(), 2);

    // Persisted conflict groups use the same unit as the conflict summary.
    let summary = svc.get_sync_conflict_summary().await.unwrap();
    let mut all_enabled: HashSet<String> = ["pan115-main", "pan123-bak"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    let counts = svc
        .repo
        .get_persisted_anomaly_counts(&all_enabled)
        .await
        .unwrap();
    assert_eq!(counts.conflict_group_count, summary.conflicts.len() as u64);
    assert_eq!(counts.conflict_group_count, 1);

    // Disabling the drive that owns every persisted anomaly clears them from the
    // catalog, matching the anomaly list and item detail views.
    registry
        .drives
        .lock()
        .unwrap()
        .retain(|d| d.drive_id != "pan123-bak");
    all_enabled.remove("pan123-bak");
    let only_main = svc.query_catalog(&CatalogQuery::default()).await.unwrap();
    assert_eq!(only_main.summary.shadowed_file_count, 0);
    assert_eq!(only_main.summary.orphaned_file_count, 0);
    assert_eq!(only_main.summary.shadowed_item_count, 0);
    assert_eq!(only_main.summary.orphaned_item_count, 0);
    let movie_row = only_main
        .items
        .iter()
        .find(|row| row.tmdb_id == 27205)
        .unwrap();
    assert_eq!(movie_row.shadowed_count, 0);
    assert_eq!(movie_row.orphaned_count, 0);
    let shadowed_none = svc
        .query_catalog(&CatalogQuery {
            anomaly: CatalogAnomalyFilter::Shadowed,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(shadowed_none.total, 0);
    let detail = svc
        .get_item_detail(movie.record.media_item.id, "https://stream.example/d")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(detail.movie_files[0].shadowed_files.len(), 0);
    assert_eq!(detail.orphaned_files.len(), 0);
    assert_eq!(svc.list_anomalies().await.unwrap().shadowed_files.len(), 0);
}

#[tokio::test]
async fn probe_library_file_resolves_302_redacts_secrets_and_maps_errors() {
    let repo = Arc::new(InMemoryMediaLibraryRepo::default());
    let registry = Arc::new(TestDriveRegistry::with_drives(vec![reg_drive(
        "pan115-main",
        "115 主盘",
        DriveProviderKind::Pan115,
        "/Emby",
        100,
    )]));

    let video = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: MediaItemUpsert {
                media_type: MediaType::Movie,
                tmdb_id: 27205,
                title: "Inception".into(),
                original_title: None,
                year: Some("2010".into()),
                category: Some("电影".into()),
                subcategory: None,
                library_dir_rel_path: "电影/Inception (2010) {tmdb-27205}".into(),
            },
            episode: None,
            drive_file: DriveFileUpsert {
                drive_id: "pan115-main".into(),
                remote_file_id: "pc-115-vid".into(),
                parent_remote_file_id: None,
                file_name: "Inception.mkv".into(),
                remote_path: "/Emby/电影/Inception (2010) {tmdb-27205}/Inception.mkv".into(),
                is_dir: false,
                size: 1000,
                hash: None,
                provider_meta_json: Some(r#"{"pickcode":"pc-115-vid"}"#.into()),
            },
            library_file: LibraryFileMetadataInput {
                file_role: LibraryFileRole::Video,
                subtitle_lang: None,
                logical_rel_path: "电影/Inception (2010) {tmdb-27205}/Inception.mkv".into(),
                file_name: "Inception.mkv".into(),
                extension: "mkv".into(),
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
    let sub = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: MediaItemUpsert {
                media_type: MediaType::Movie,
                tmdb_id: 27205,
                title: "Inception".into(),
                original_title: None,
                year: Some("2010".into()),
                category: Some("电影".into()),
                subcategory: None,
                library_dir_rel_path: "电影/Inception (2010) {tmdb-27205}".into(),
            },
            episode: None,
            drive_file: DriveFileUpsert {
                drive_id: "pan115-main".into(),
                remote_file_id: "sub-1".into(),
                parent_remote_file_id: None,
                file_name: "Inception.zh.srt".into(),
                remote_path: "/Emby/电影/Inception (2010) {tmdb-27205}/Inception.zh.srt".into(),
                is_dir: false,
                size: 50,
                hash: None,
                provider_meta_json: None,
            },
            library_file: LibraryFileMetadataInput {
                file_role: LibraryFileRole::Subtitle,
                subtitle_lang: Some("zh".into()),
                logical_rel_path: "电影/Inception (2010) {tmdb-27205}/Inception.zh.srt".into(),
                file_name: "Inception.zh.srt".into(),
                extension: "srt".into(),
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

    let source = RecordingUrlSource::default();
    let cache = MemoryUrlCache::default();
    let resolver = Arc::new(ResolveDownloadUrlService::new_with_library(
        cache,
        source.clone(),
        repo.clone(),
        registry.clone(),
    ));
    let svc = MediaLibraryWorkbenchService::new(repo, registry, Some(resolver), "/strm");

    // 1. Resolve target with default UA fallback + query redaction
    let ok_res = svc
        .probe_library_file(video.record.library_file.id, None)
        .await
        .unwrap();
    assert!(ok_res.ok);
    assert!(ok_res.error.is_none());
    assert_eq!(
        ok_res.redacted_url.as_deref(),
        Some("https://cdn.example.com/file.mkv?t=***&k=***")
    );
    assert_eq!(
        source.requests.lock().unwrap()[0].user_agent.as_deref(),
        Some(DEFAULT_PROBE_USER_AGENT)
    );

    // 2. Upstream failure preserves domain AppError
    *source.response.lock().unwrap() = Some(Err(AppError::Unauthorized("expired".into())));
    let unauth = svc
        .probe_library_file(video.record.library_file.id, Some("Mozilla/5.0"))
        .await
        .unwrap();
    assert!(!unauth.ok);
    assert!(matches!(unauth.error, Some(AppError::Unauthorized(_))));
    assert!(unauth.redacted_url.is_none());

    // 3. Subtitle file probe returns InvalidParameter
    let sub_err = svc
        .probe_library_file(sub.record.library_file.id, None)
        .await
        .unwrap_err();
    assert!(matches!(sub_err, AppError::InvalidParameter(_)));
}
