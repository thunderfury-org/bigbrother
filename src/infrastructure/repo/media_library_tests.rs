use std::{collections::HashSet, sync::Arc};

use sea_orm::{ConnectionTrait, DbBackend, Statement};

use super::*;
use crate::infrastructure::db::connect_in_memory_test_db;
use bigbrother_application::ports::{
    CommitLibraryFileInput, DriveDirInput, DriveFileRecord, DriveFileSyncState, DriveFileUpsert,
    DriveSyncStateUpsert, EpisodeSlotInput, LibraryFileMetadataInput, MediaItemUpsert,
    MediaLibraryRepo, OrphanMediaItemLink, PersistedAnomalyCounts, PersistedDriveSyncStatus,
    ShadowedDriveFileLink,
};
use bigbrother_domain::{
    error::AppError, library::LibraryFileRole, media::MediaType, share::FileHash,
};

async fn setup() -> (MediaLibraryRepo, sea_orm::DatabaseConnection) {
    let db = connect_in_memory_test_db().await;
    let repo: MediaLibraryRepo = Arc::new(SeaOrmMediaLibraryRepository::new(db.clone()));
    (repo, db)
}

fn movie_item(tmdb_id: u32, title: &str) -> MediaItemUpsert {
    MediaItemUpsert {
        media_type: MediaType::Movie,
        tmdb_id,
        title: title.to_owned(),
        original_title: Some(format!("{title} Original")),
        year: Some("2010".to_owned()),
        category: Some("电影".to_owned()),
        subcategory: Some("欧美".to_owned()),
        library_dir_rel_path: format!("电影/欧美/{title} (2010) {{tmdb-{tmdb_id}}}"),
    }
}

fn tv_item(tmdb_id: u32, title: &str) -> MediaItemUpsert {
    MediaItemUpsert {
        media_type: MediaType::Tv,
        tmdb_id,
        title: title.to_owned(),
        original_title: Some(format!("{title} Original")),
        year: Some("2020".to_owned()),
        category: Some("电视剧".to_owned()),
        subcategory: Some("欧美".to_owned()),
        library_dir_rel_path: format!("电视剧/欧美/{title} (2020) {{tmdb-{tmdb_id}}}"),
    }
}

fn video_meta(rel_path: &str, file_name: &str) -> LibraryFileMetadataInput {
    LibraryFileMetadataInput {
        file_role: LibraryFileRole::Video,
        subtitle_lang: None,
        logical_rel_path: rel_path.to_owned(),
        file_name: file_name.to_owned(),
        extension: ".mkv".to_owned(),
        resolution: Some("2160p".to_owned()),
        quality: Some("WEB-DL".to_owned()),
        video_codec: Some("H265".to_owned()),
        audio_codec: Some("AAC".to_owned()),
        hdr: Some("HDR10".to_owned()),
        release_group: Some("CTRL".to_owned()),
    }
}

fn subtitle_meta(rel_path: &str, file_name: &str, lang: &str) -> LibraryFileMetadataInput {
    LibraryFileMetadataInput {
        file_role: LibraryFileRole::Subtitle,
        subtitle_lang: Some(lang.to_owned()),
        logical_rel_path: rel_path.to_owned(),
        file_name: file_name.to_owned(),
        extension: ".srt".to_owned(),
        resolution: None,
        quality: None,
        video_codec: None,
        audio_codec: None,
        hdr: None,
        release_group: None,
    }
}

#[tokio::test]
async fn commit_movie_video_and_subtitles_and_query_by_id_and_media() {
    let (repo, _) = setup().await;

    let video = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: movie_item(27205, "Inception"),
            episode: None,
            drive_file: DriveFileUpsert {
                drive_id: "pan115-main".into(),
                remote_file_id: "pc_abc123".into(),
                parent_remote_file_id: Some("cid_1".into()),
                file_name: "Inception.2010.2160p.mkv".into(),
                remote_path:
                    "/Emby/电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.2160p.mkv".into(),
                is_dir: false,
                size: 15_000_000_000,
                hash: Some(FileHash::Sha1("a".repeat(40))),
                provider_meta_json: Some(r#"{"pickcode":"pc_abc123"}"#.into()),
            },
            library_file: video_meta(
                "电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.2160p.mkv",
                "Inception.2010.2160p.mkv",
            ),
        })
        .await
        .unwrap();

    assert!(video.replaced_drive_file.is_none());
    let lf_id = video.record.library_file.id;

    repo.commit_library_file_binding(&CommitLibraryFileInput {
        media_item: movie_item(27205, "Inception"),
        episode: None,
        drive_file: DriveFileUpsert {
            drive_id: "pan115-main".into(),
            remote_file_id: "sub_zh_1".into(),
            parent_remote_file_id: Some("cid_1".into()),
            file_name: "Inception.2010.2160p.zh-CN.srt".into(),
            remote_path:
                "/Emby/电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.2160p.zh-CN.srt"
                    .into(),
            is_dir: false,
            size: 64_000,
            hash: Some(FileHash::Sha1("b".repeat(40))),
            provider_meta_json: None,
        },
        library_file: subtitle_meta(
            "电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.2160p.zh-CN.srt",
            "Inception.2010.2160p.zh-CN.srt",
            "zh-CN",
        ),
    })
    .await
    .unwrap();

    let fetched = repo
        .get_library_file_with_drive_file(lf_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fetched.media_item.tmdb_id, 27205);
    assert_eq!(fetched.season_number, None);
    assert_eq!(fetched.episode_number, None);
    assert_eq!(fetched.drive_file.drive_id, "pan115-main");
    assert_eq!(fetched.drive_file.remote_file_id, "pc_abc123");
    assert_eq!(
        fetched.drive_file.provider_meta_json.as_deref(),
        Some(r#"{"pickcode":"pc_abc123"}"#)
    );
    assert_eq!(fetched.library_file.size, 15_000_000_000);

    let all_for_movie = repo
        .find_media_library_files(MediaType::Movie, 27205, None, None)
        .await
        .unwrap();
    assert_eq!(all_for_movie.len(), 2);
    assert_eq!(
        all_for_movie[0].library_file.file_role,
        LibraryFileRole::Video
    );
    assert_eq!(
        all_for_movie[1].library_file.file_role,
        LibraryFileRole::Subtitle
    );
}

#[tokio::test]
async fn commit_tv_episodes_and_query_by_season_and_episode() {
    let (repo, _) = setup().await;

    for (season, ep, fid) in [(1, 1, "f1"), (1, 2, "f2"), (2, 1, "f3")] {
        repo.commit_library_file_binding(&CommitLibraryFileInput {
            media_item: tv_item(1399, "Show"),
            episode: Some(EpisodeSlotInput {
                season_number: season,
                season_rel_path: format!("电视剧/欧美/Show (2020) {{tmdb-1399}}/Season {season:02}"),
                episode_number: ep,
                second_episode_number: None,
            }),
            drive_file: DriveFileUpsert {
                drive_id: "pan123-main".into(),
                remote_file_id: fid.into(),
                parent_remote_file_id: Some("10".into()),
                file_name: format!("Show.2020.S{season:02}E{ep:02}.mkv"),
                remote_path: format!(
                    "/Media/电视剧/欧美/Show (2020) {{tmdb-1399}}/Season {season:02}/Show.2020.S{season:02}E{ep:02}.mkv"
                ),
                is_dir: false,
                size: 2_000_000_000,
                hash: Some(FileHash::Md5("c".repeat(32))),
                provider_meta_json: None,
            },
            library_file: video_meta(
                &format!(
                    "电视剧/欧美/Show (2020) {{tmdb-1399}}/Season {season:02}/Show.2020.S{season:02}E{ep:02}.mkv"
                ),
                &format!("Show.2020.S{season:02}E{ep:02}.mkv"),
            ),
        })
        .await
        .unwrap();
    }

    let s1e2 = repo
        .find_media_library_files(MediaType::Tv, 1399, Some(1), Some(2))
        .await
        .unwrap();
    assert_eq!(s1e2.len(), 1);
    assert_eq!(s1e2[0].season_number, Some(1));
    assert_eq!(s1e2[0].episode_number, Some(2));
    assert_eq!(s1e2[0].drive_file.remote_file_id, "f2");

    let s1 = repo
        .find_media_library_files(MediaType::Tv, 1399, Some(1), None)
        .await
        .unwrap();
    assert_eq!(s1.len(), 2);

    let all = repo
        .find_media_library_files(MediaType::Tv, 1399, None, None)
        .await
        .unwrap();
    assert_eq!(all.len(), 3);
}

#[tokio::test]
async fn cross_drive_upgrade_replaces_binding_preserves_library_id_and_flags_orphan() {
    let (repo, _) = setup().await;

    let initial = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: movie_item(550, "Fight Club"),
            episode: None,
            drive_file: DriveFileUpsert {
                drive_id: "pan115-main".into(),
                remote_file_id: "old_115_id".into(),
                parent_remote_file_id: Some("100".into()),
                file_name: "Fight.Club.1999.1080p.mkv".into(),
                remote_path:
                    "/Emby/电影/欧美/Fight Club (1999) {tmdb-550}/Fight.Club.1999.1080p.mkv".into(),
                is_dir: false,
                size: 10_000_000_000,
                hash: Some(FileHash::Sha1("1".repeat(40))),
                provider_meta_json: None,
            },
            library_file: video_meta(
                "电影/欧美/Fight Club (1999) {tmdb-550}/Fight.Club.1999.1080p.mkv",
                "Fight.Club.1999.1080p.mkv",
            ),
        })
        .await
        .unwrap();

    let lf_id = initial.record.library_file.id;
    let old_df_id = initial.record.drive_file.id;

    let upgraded = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: movie_item(550, "Fight Club"),
            episode: None,
            drive_file: DriveFileUpsert {
                drive_id: "pan123-main".into(),
                remote_file_id: "998877".into(),
                parent_remote_file_id: Some("200".into()),
                file_name: "Fight.Club.1999.2160p.mkv".into(),
                remote_path: "/Media/电影/欧美/Fight Club (1999) {tmdb-550}/Fight.Club.1999.2160p.mkv".into(),
                is_dir: false,
                size: 25_000_000_000,
                hash: Some(FileHash::Md5("2".repeat(32))),
                provider_meta_json: None,
            },
            library_file: video_meta(
                "电影/欧美/Fight Club (1999) {tmdb-550}/Fight.Club.1999.2160p.mkv",
                "Fight.Club.1999.2160p.mkv",
            ),
        })
        .await
        .unwrap();

    assert_eq!(upgraded.record.library_file.id, lf_id);
    assert_eq!(upgraded.record.drive_file.drive_id, "pan123-main");
    assert_eq!(upgraded.record.library_file.size, 25_000_000_000);
    let replaced = upgraded.replaced_drive_file.unwrap();
    assert_eq!(replaced.id, old_df_id);
    assert_eq!(replaced.drive_id, "pan115-main");

    // Active drive file cannot be deleted while bound (ON DELETE RESTRICT).
    let restrict_err = repo
        .delete_drive_file_by_id(upgraded.record.drive_file.id)
        .await
        .unwrap_err();
    assert!(matches!(restrict_err, AppError::InvalidParameter(_)));

    // Replaced drive file can be marked orphaned and listed via drive inventory, then deleted once cleaned up.
    repo.mark_drive_file_orphaned(old_df_id, "remote trash timed out")
        .await
        .unwrap();
    let orphans: Vec<_> = repo
        .list_drive_files_by_drive("pan115-main")
        .await
        .unwrap()
        .into_iter()
        .filter(|df| df.is_orphaned)
        .collect();
    assert_eq!(orphans.len(), 1);
    assert_eq!(orphans[0].id, old_df_id);
    assert!(orphans[0].is_orphaned);
    assert_eq!(
        orphans[0].orphaned_reason.as_deref(),
        Some("remote trash timed out")
    );

    repo.delete_drive_file_by_id(old_df_id).await.unwrap();
    assert!(
        !repo
            .list_drive_files_by_drive("pan115-main")
            .await
            .unwrap()
            .into_iter()
            .any(|df| df.is_orphaned)
    );
}

#[tokio::test]
async fn strict_one_to_one_binding_rejects_duplicate_drive_file_and_second_video() {
    let (repo, db) = setup().await;

    let first = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: movie_item(100, "Movie A"),
            episode: None,
            drive_file: DriveFileUpsert {
                drive_id: "pan123-main".into(),
                remote_file_id: "shared_remote_1".into(),
                parent_remote_file_id: Some("1".into()),
                file_name: "MovieA.mkv".into(),
                remote_path: "/Media/MovieA.mkv".into(),
                is_dir: false,
                size: 1000,
                hash: None,
                provider_meta_json: None,
            },
            library_file: video_meta(
                "电影/欧美/Movie A (2010) {tmdb-100}/MovieA.mkv",
                "MovieA.mkv",
            ),
        })
        .await
        .unwrap();

    // Another media item cannot bind to the same active drive_file (UNIQUE(active_drive_file_id)).
    let err = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: movie_item(200, "Movie B"),
            episode: None,
            drive_file: DriveFileUpsert {
                drive_id: "pan123-main".into(),
                remote_file_id: "shared_remote_1".into(),
                parent_remote_file_id: Some("1".into()),
                file_name: "MovieB.mkv".into(),
                remote_path: "/Media/MovieB.mkv".into(),
                is_dir: false,
                size: 1000,
                hash: None,
                provider_meta_json: None,
            },
            library_file: video_meta(
                "电影/欧美/Movie B (2010) {tmdb-200}/MovieB.mkv",
                "MovieB.mkv",
            ),
        })
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::InvalidParameter(_)));

    // Even inserting a second drive_file + trying to insert a second 'video' row for Movie A fails at DB level.
    repo.reconcile_drive_inventory(
        "quark-main",
        &[DriveFileUpsert {
            drive_id: "quark-main".into(),
            remote_file_id: "q_2".into(),
            parent_remote_file_id: None,
            file_name: "MovieA.dup.mkv".into(),
            remote_path: "/Media/MovieA.dup.mkv".into(),
            is_dir: false,
            size: 2000,
            hash: None,
            provider_meta_json: None,
        }],
        1,
    )
    .await
    .unwrap();
    let extra_df = repo.list_drive_files_by_drive("quark-main").await.unwrap();

    let sql_err = db
        .execute_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            r#"
            INSERT INTO "library_file" (
                "media_item_id", "media_episode_id", "file_role", "logical_rel_path",
                "file_name", "extension", "size", "active_drive_file_id", "created_at", "updated_at"
            ) VALUES (?, NULL, 'video', 'dup.mkv', 'dup.mkv', '.mkv', 2000, ?, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
            "#,
            [first.record.media_item.id.into(), extra_df[0].id.into()],
        ))
        .await
        .unwrap_err();
    assert!(sql_err.to_string().contains("UNIQUE"));
}

#[tokio::test]
async fn find_drive_files_by_remote_id_and_has_any_drive_files() {
    let (repo, _) = setup().await;
    assert!(!repo.has_any_drive_files("pan123-main").await.unwrap());

    repo.reconcile_drive_inventory(
        "pan123-main",
        &[DriveFileUpsert {
            drive_id: "pan123-main".into(),
            remote_file_id: "12345678".into(),
            parent_remote_file_id: Some("0".into()),
            file_name: "Legacy.mkv".into(),
            remote_path: "/Media/Legacy.mkv".into(),
            is_dir: false,
            size: 777,
            hash: None,
            provider_meta_json: None,
        }],
        1,
    )
    .await
    .unwrap();

    assert!(repo.has_any_drive_files("pan123-main").await.unwrap());
    assert!(!repo.has_any_drive_files("pan115-main").await.unwrap());

    let any_drive = repo
        .find_drive_files_by_remote_id("12345678")
        .await
        .unwrap();
    assert_eq!(any_drive.len(), 1);
    assert_eq!(any_drive[0].drive_id, "pan123-main");
    assert_eq!(any_drive[0].file_name, "Legacy.mkv");
}

#[tokio::test]
async fn directory_cache_normalizes_resolves_and_invalidates_subtree_safely() {
    let (repo, _) = setup().await;

    repo.upsert_drive_dirs(
        "pan123-main",
        &[
            DriveDirInput {
                remote_file_id: "10".into(),
                parent_remote_file_id: Some("0".into()),
                file_name: "电影".into(),
                remote_path: "Media/电影/".into(),
            },
            DriveDirInput {
                remote_file_id: "11".into(),
                parent_remote_file_id: Some("10".into()),
                file_name: "欧美".into(),
                remote_path: "/Media//电影/欧美".into(),
            },
            DriveDirInput {
                remote_file_id: "12".into(),
                parent_remote_file_id: Some("11".into()),
                file_name: "Inception (2010) {tmdb-27205}".into(),
                remote_path: "/Media/电影/欧美/Inception (2010) {tmdb-27205}".into(),
            },
            DriveDirInput {
                remote_file_id: "20".into(),
                parent_remote_file_id: Some("0".into()),
                file_name: "电影_备份".into(),
                remote_path: "/Media/电影_备份".into(),
            },
        ],
    )
    .await
    .unwrap();

    assert_eq!(
        repo.resolve_drive_dir_id("pan123-main", "///Media//电影/欧美/")
            .await
            .unwrap()
            .as_deref(),
        Some("11")
    );

    let removed = repo
        .invalidate_drive_dir_subtree("pan123-main", "/Media/电影/")
        .await
        .unwrap();
    assert_eq!(removed, 3);
    assert_eq!(
        repo.resolve_drive_dir_id("pan123-main", "/Media/电影/欧美")
            .await
            .unwrap(),
        None
    );
    // Sibling prefix with '_' must NOT be treated as wildcard or child.
    assert_eq!(
        repo.resolve_drive_dir_id("pan123-main", "/Media/电影_备份")
            .await
            .unwrap()
            .as_deref(),
        Some("20")
    );
}

#[tokio::test]
async fn reconcile_drive_inventory_prunes_unbound_and_marks_bound_missing() {
    let (repo, _) = setup().await;

    let bound = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: movie_item(400, "Gone Girl"),
            episode: None,
            drive_file: DriveFileUpsert {
                drive_id: "pan123-main".into(),
                remote_file_id: "bound_1".into(),
                parent_remote_file_id: Some("dir_1".into()),
                file_name: "Gone.Girl.mkv".into(),
                remote_path: "/Media/Gone.Girl.mkv".into(),
                is_dir: false,
                size: 4000,
                hash: None,
                provider_meta_json: None,
            },
            library_file: video_meta(
                "电影/欧美/Gone Girl (2014) {tmdb-400}/Gone.Girl.mkv",
                "Gone.Girl.mkv",
            ),
        })
        .await
        .unwrap();

    repo.reconcile_drive_inventory(
        "pan123-main",
        &[DriveFileUpsert {
            drive_id: "pan123-main".into(),
            remote_file_id: "unbound_1".into(),
            parent_remote_file_id: None,
            file_name: "Extra.mkv".into(),
            remote_path: "/Media/Extra.mkv".into(),
            is_dir: false,
            size: 100,
            hash: None,
            provider_meta_json: None,
        }],
        1,
    )
    .await
    .unwrap();
    let extra = repo
        .list_drive_files_by_drive("pan123-main")
        .await
        .unwrap()
        .into_iter()
        .find(|d| d.remote_file_id == "unbound_1")
        .unwrap();

    let res = repo
        .reconcile_drive_inventory(
            "pan123-main",
            &[DriveFileUpsert {
                drive_id: "pan123-main".into(),
                remote_file_id: "new_1".into(),
                parent_remote_file_id: None,
                file_name: "New.mkv".into(),
                remote_path: "/Media/New.mkv".into(),
                is_dir: false,
                size: 9000,
                hash: None,
                provider_meta_json: None,
            }],
            42,
        )
        .await
        .unwrap();

    assert_eq!(res.upserted_count, 1);
    assert_eq!(res.pruned_drive_file_ids, vec![extra.id]);
    assert_eq!(res.missing_bound_drive_files.len(), 1);
    assert_eq!(
        res.missing_bound_drive_files[0].id,
        bound.record.drive_file.id
    );
    assert_eq!(
        res.missing_bound_drive_files[0].sync_state,
        DriveFileSyncState::Missing
    );

    let former_df = repo
        .delete_library_file(bound.record.library_file.id)
        .await
        .unwrap()
        .unwrap();
    repo.delete_drive_file_by_id(former_df.id).await.unwrap();
    let pruned_nodes = repo.prune_empty_media_nodes().await.unwrap();
    assert_eq!(pruned_nodes, 1);
    assert!(repo.list_all_library_files().await.unwrap().is_empty());
}

#[tokio::test]
async fn browse_search_tree_and_delete_media_item() {
    let (repo, _) = setup().await;

    repo.commit_library_file_binding(&CommitLibraryFileInput {
        media_item: movie_item(27205, "Inception"),
        episode: None,
        drive_file: DriveFileUpsert {
            drive_id: "pan123-main".into(),
            remote_file_id: "m1".into(),
            parent_remote_file_id: None,
            file_name: "Inception.mkv".into(),
            remote_path: "/Media/Inception.mkv".into(),
            is_dir: false,
            size: 1000,
            hash: None,
            provider_meta_json: None,
        },
        library_file: video_meta(
            "电影/欧美/Inception (2010) {tmdb-27205}/Inception.mkv",
            "Inception.mkv",
        ),
    })
    .await
    .unwrap();

    let tv = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: tv_item(1399, "Game of Thrones"),
            episode: Some(EpisodeSlotInput {
                season_number: 1,
                season_rel_path: "电视剧/欧美/Game of Thrones (2020) {tmdb-1399}/Season 01".into(),
                episode_number: 1,
                second_episode_number: None,
            }),
            drive_file: DriveFileUpsert {
                drive_id: "quark-main".into(),
                remote_file_id: "q1".into(),
                parent_remote_file_id: None,
                file_name: "S01E01.mkv".into(),
                remote_path: "/Quark/S01E01.mkv".into(),
                is_dir: false,
                size: 2000,
                hash: None,
                provider_meta_json: None,
            },
            library_file: video_meta(
                "电视剧/欧美/Game of Thrones (2020) {tmdb-1399}/Season 01/S01E01.mkv",
                "S01E01.mkv",
            ),
        })
        .await
        .unwrap();

    let items = repo.list_media_items().await.unwrap();
    assert_eq!(items.len(), 2);

    let search = repo.search_media_items("1399", 10).await.unwrap();
    assert_eq!(search.len(), 1);
    assert_eq!(search[0].item.title, "Game of Thrones");
    assert_eq!(search[0].drive_ids, vec!["quark-main"]);
    assert_eq!(search[0].library_file_count, 1);

    let tree = repo
        .get_media_item_tree(MediaType::Tv, 1399)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tree.seasons.len(), 1);
    assert_eq!(tree.seasons[0].episodes.len(), 1);
    assert_eq!(tree.seasons[0].episodes[0].files.len(), 1);
    assert_eq!(
        repo.get_media_item_tree_by_id(tv.record.media_item.id)
            .await
            .unwrap()
            .unwrap()
            .item
            .tmdb_id,
        1399
    );

    let deleted_dfs = repo
        .delete_media_item(tv.record.media_item.id)
        .await
        .unwrap();
    assert_eq!(deleted_dfs.len(), 1);
    assert_eq!(deleted_dfs[0].drive_id, "quark-main");
    assert!(
        repo.get_media_item_tree(MediaType::Tv, 1399)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        repo.list_drive_files_by_drive("quark-main")
            .await
            .unwrap()
            .is_empty()
    );
    // Movie remains intact.
    assert_eq!(repo.list_media_items().await.unwrap().len(), 1);
}

#[tokio::test]
async fn drive_sync_state_upserts_and_preserves_other_drives() {
    use chrono::TimeZone;

    let (repo, _) = setup().await;
    let t1 = chrono::Utc.with_ymd_and_hms(2026, 12, 17, 1, 0, 0).unwrap();
    let t2 = chrono::Utc.with_ymd_and_hms(2026, 12, 17, 1, 1, 0).unwrap();
    let t3 = chrono::Utc.with_ymd_and_hms(2026, 12, 17, 2, 0, 0).unwrap();
    let t4 = chrono::Utc
        .with_ymd_and_hms(2026, 12, 17, 2, 0, 30)
        .unwrap();

    let saved = repo
        .upsert_drive_sync_states(&[
            DriveSyncStateUpsert {
                drive_id: "pan115-main".into(),
                status: PersistedDriveSyncStatus::Succeeded,
                started_at: t1,
                finished_at: t2,
                error: None,
                scanned_files: 100,
                scanned_dirs: 20,
                upserted_files: 120,
                pruned_files: 2,
                strm_created: 5,
                strm_modified: 1,
                strm_deleted: 0,
                strm_unchanged: 94,
                skipped_unmatched: 3,
            },
            DriveSyncStateUpsert {
                drive_id: "pan123-main".into(),
                status: PersistedDriveSyncStatus::Failed,
                started_at: t1,
                finished_at: t2,
                error: Some("rate limited".into()),
                scanned_files: 0,
                scanned_dirs: 0,
                upserted_files: 0,
                pruned_files: 0,
                strm_created: 0,
                strm_modified: 0,
                strm_deleted: 0,
                strm_unchanged: 0,
                skipped_unmatched: 0,
            },
        ])
        .await
        .unwrap();
    assert_eq!(saved.len(), 2);

    // Update only pan123-main; pan115-main must remain untouched.
    repo.upsert_drive_sync_states(&[DriveSyncStateUpsert {
        drive_id: "pan123-main".into(),
        status: PersistedDriveSyncStatus::Succeeded,
        started_at: t3,
        finished_at: t4,
        error: None,
        scanned_files: 50,
        scanned_dirs: 10,
        upserted_files: 60,
        pruned_files: 0,
        strm_created: 2,
        strm_modified: 0,
        strm_deleted: 0,
        strm_unchanged: 48,
        skipped_unmatched: 0,
    }])
    .await
    .unwrap();

    let all = repo.list_drive_sync_states().await.unwrap();
    assert_eq!(all.len(), 2);
    let p115 = all.iter().find(|r| r.drive_id == "pan115-main").unwrap();
    assert_eq!(p115.status, PersistedDriveSyncStatus::Succeeded);
    assert_eq!(p115.scanned_files, 100);
    assert_eq!(p115.scanned_dirs, 20);
    assert_eq!(p115.strm_created, 5);
    let p123 = all.iter().find(|r| r.drive_id == "pan123-main").unwrap();
    assert_eq!(p123.status, PersistedDriveSyncStatus::Succeeded);
    assert_eq!(p123.error, None);
    assert_eq!(p123.scanned_files, 50);
    assert_eq!(p123.scanned_dirs, 10);
    assert_eq!(p123.started_at, t3);
}

#[tokio::test]
async fn catalog_stats_anomaly_queries_and_partial_season_episode_deletes() {
    let (repo, db) = setup().await;

    // Seed TV show with S01E01, S01E02, S02E01 + subtitles.
    let s1e1 = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: tv_item(1429, "Attack on Titan"),
            episode: Some(EpisodeSlotInput {
                season_number: 1,
                season_rel_path: "电视剧/欧美/Attack on Titan (2020) {tmdb-1429}/Season 01".into(),
                episode_number: 1,
                second_episode_number: None,
            }),
            drive_file: DriveFileUpsert {
                drive_id: "pan115-main".into(),
                remote_file_id: "aot_s1e1".into(),
                parent_remote_file_id: None,
                file_name: "S01E01.mkv".into(),
                remote_path:
                    "/Media/电视剧/欧美/Attack on Titan (2020) {tmdb-1429}/Season 01/S01E01.mkv"
                        .into(),
                is_dir: false,
                size: 1_000,
                hash: None,
                provider_meta_json: None,
            },
            library_file: video_meta(
                "电视剧/欧美/Attack on Titan (2020) {tmdb-1429}/Season 01/S01E01.mkv",
                "S01E01.mkv",
            ),
        })
        .await
        .unwrap();

    let s1e2 = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: tv_item(1429, "Attack on Titan"),
            episode: Some(EpisodeSlotInput {
                season_number: 1,
                season_rel_path: "电视剧/欧美/Attack on Titan (2020) {tmdb-1429}/Season 01".into(),
                episode_number: 2,
                second_episode_number: None,
            }),
            drive_file: DriveFileUpsert {
                drive_id: "pan115-main".into(),
                remote_file_id: "aot_s1e2".into(),
                parent_remote_file_id: None,
                file_name: "S01E02.mkv".into(),
                remote_path:
                    "/Media/电视剧/欧美/Attack on Titan (2020) {tmdb-1429}/Season 01/S01E02.mkv"
                        .into(),
                is_dir: false,
                size: 2_000,
                hash: None,
                provider_meta_json: None,
            },
            library_file: video_meta(
                "电视剧/欧美/Attack on Titan (2020) {tmdb-1429}/Season 01/S01E02.mkv",
                "S01E02.mkv",
            ),
        })
        .await
        .unwrap();

    let s2e1 = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: tv_item(1429, "Attack on Titan"),
            episode: Some(EpisodeSlotInput {
                season_number: 2,
                season_rel_path: "电视剧/欧美/Attack on Titan (2020) {tmdb-1429}/Season 02".into(),
                episode_number: 1,
                second_episode_number: None,
            }),
            drive_file: DriveFileUpsert {
                drive_id: "pan123-main".into(),
                remote_file_id: "aot_s2e1".into(),
                parent_remote_file_id: None,
                file_name: "S02E01.mkv".into(),
                remote_path:
                    "/Media/电视剧/欧美/Attack on Titan (2020) {tmdb-1429}/Season 02/S02E01.mkv"
                        .into(),
                is_dir: false,
                size: 3_000,
                hash: None,
                provider_meta_json: None,
            },
            library_file: video_meta(
                "电视剧/欧美/Attack on Titan (2020) {tmdb-1429}/Season 02/S02E01.mkv",
                "S02E01.mkv",
            ),
        })
        .await
        .unwrap();

    // Seed an unbound active shadowed drive_file and an orphaned drive_file.
    repo.reconcile_drive_inventory(
        "pan123-main",
        &[
            DriveFileUpsert {
                drive_id: "pan123-main".into(),
                remote_file_id: "aot_s2e1".into(),
                parent_remote_file_id: None,
                file_name: "S02E01.mkv".into(),
                remote_path:
                    "/Media/电视剧/欧美/Attack on Titan (2020) {tmdb-1429}/Season 02/S02E01.mkv"
                        .into(),
                is_dir: false,
                size: 3_000,
                hash: None,
                provider_meta_json: None,
            },
            DriveFileUpsert {
                drive_id: "pan123-main".into(),
                remote_file_id: "aot_s1e1_shadow".into(),
                parent_remote_file_id: None,
                file_name: "S01E01.mkv".into(),
                remote_path:
                    "/Media/电视剧/欧美/Attack on Titan (2020) {tmdb-1429}/Season 01/S01E01.mkv"
                        .into(),
                is_dir: false,
                size: 500,
                hash: None,
                provider_meta_json: None,
            },
            DriveFileUpsert {
                drive_id: "pan123-main".into(),
                remote_file_id: "orphan_1".into(),
                parent_remote_file_id: None,
                file_name: "S01E01.old.mkv".into(),
                remote_path:
                    "/Media/电视剧/欧美/Attack on Titan (2020) {tmdb-1429}/Season 01/S01E01.old.mkv"
                        .into(),
                is_dir: false,
                size: 400,
                hash: None,
                provider_meta_json: None,
            },
        ],
        10,
    )
    .await
    .unwrap();

    let orphan_row = repo
        .find_drive_files_by_remote_id("orphan_1")
        .await
        .unwrap()
        .pop()
        .unwrap();
    repo.mark_drive_file_orphaned(orphan_row.id, "trash failed")
        .await
        .unwrap();

    let rows = repo.list_media_item_catalog_rows().await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].season_count, 2);
    assert_eq!(rows[0].episode_count, 3);
    assert_eq!(rows[0].library_file_count, 3);
    assert_eq!(rows[0].total_size, 6_000);
    assert_eq!(rows[0].resolutions, vec!["2160p"]);
    assert_eq!(rows[0].video_codecs, vec!["H265"]);
    assert_eq!(rows[0].hdr_formats, vec!["HDR10"]);
    assert_eq!(rows[0].drive_ids, vec!["pan115-main", "pan123-main"]);

    let unbound = SeaOrmMediaLibraryRepository::new(db)
        .list_unbound_active_drive_files()
        .await
        .unwrap();
    assert_eq!(unbound.len(), 1);
    assert_eq!(unbound[0].remote_file_id, "aot_s1e1_shadow");

    let orphans = repo.list_orphaned_drive_files().await.unwrap();
    assert_eq!(orphans.len(), 1);
    assert_eq!(orphans[0].id, orphan_row.id);

    assert!(
        repo.is_drive_file_bound(s1e1.record.drive_file.id)
            .await
            .unwrap()
    );
    assert!(!repo.is_drive_file_bound(unbound[0].id).await.unwrap());

    let item_id = s1e1.record.media_item.id;

    // Delete S01E01 only -> S01E02 stays, Season 1 stays.
    let del_ep = repo.delete_media_episode(item_id, 1, 1).await.unwrap();
    assert_eq!(del_ep.len(), 1);
    assert_eq!(del_ep[0].id, s1e1.record.drive_file.id);
    assert!(
        repo.get_drive_file_by_id(s1e1.record.drive_file.id)
            .await
            .unwrap()
            .is_none()
    );

    let tree_after_ep = repo
        .get_media_item_tree_by_id(item_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tree_after_ep.seasons.len(), 2);
    assert_eq!(tree_after_ep.seasons[0].episodes.len(), 1);
    assert_eq!(
        tree_after_ep.seasons[0].episodes[0].episode.episode_number,
        2
    );

    // Delete Season 1 -> removes S01E02 and Season 1, keeps Season 2.
    let del_s1 = repo.delete_media_season(item_id, 1).await.unwrap();
    assert_eq!(del_s1.len(), 1);
    assert_eq!(del_s1[0].id, s1e2.record.drive_file.id);

    let tree_after_s1 = repo
        .get_media_item_tree_by_id(item_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tree_after_s1.seasons.len(), 1);
    assert_eq!(tree_after_s1.seasons[0].season.season_number, 2);
    assert_eq!(
        tree_after_s1.seasons[0].episodes[0].files[0].drive_file.id,
        s2e1.record.drive_file.id
    );

    // Delete Season 2 -> prunes empty media_item too.
    let del_s2 = repo.delete_media_season(item_id, 2).await.unwrap();
    assert_eq!(del_s2.len(), 1);
    assert_eq!(del_s2[0].id, s2e1.record.drive_file.id);
    assert!(
        repo.get_media_item_tree_by_id(item_id)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn persisted_anomaly_links_query_counts_and_clear_on_winner_delete() {
    let (repo, _) = setup().await;

    async fn pop_remote(repo: &MediaLibraryRepo, remote_file_id: &str) -> DriveFileRecord {
        repo.find_drive_files_by_remote_id(remote_file_id)
            .await
            .unwrap()
            .pop()
            .unwrap()
    }

    let winner = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: movie_item(27205, "Inception"),
            episode: None,
            drive_file: DriveFileUpsert {
                drive_id: "pan115-main".into(),
                remote_file_id: "m-win".into(),
                parent_remote_file_id: None,
                file_name: "Inception.2160p.mkv".into(),
                remote_path: "/Media/电影/欧美/Inception (2010) {tmdb-27205}/Inception.2160p.mkv"
                    .into(),
                is_dir: false,
                size: 10_000,
                hash: None,
                provider_meta_json: None,
            },
            library_file: video_meta(
                "电影/欧美/Inception (2010) {tmdb-27205}/Inception.2160p.mkv",
                "Inception.2160p.mkv",
            ),
        })
        .await
        .unwrap();
    let item_id = winner.record.media_item.id;
    let winner_lf_id = winner.record.library_file.id;

    repo.reconcile_drive_inventory(
        "pan123-main",
        &[
            DriveFileUpsert {
                drive_id: "pan123-main".into(),
                remote_file_id: "m-shadow".into(),
                parent_remote_file_id: None,
                file_name: "Inception.1080p.mkv".into(),
                remote_path: "/Media/电影/欧美/Inception (2010) {tmdb-27205}/Inception.1080p.mkv"
                    .into(),
                is_dir: false,
                size: 4_000,
                hash: None,
                provider_meta_json: None,
            },
            DriveFileUpsert {
                drive_id: "pan123-main".into(),
                remote_file_id: "m-orphan".into(),
                parent_remote_file_id: None,
                file_name: "Inception.720p.mkv".into(),
                remote_path: "/Media/电影/欧美/Inception (2010) {tmdb-27205}/Inception.720p.mkv"
                    .into(),
                is_dir: false,
                size: 1_000,
                hash: None,
                provider_meta_json: None,
            },
        ],
        1,
    )
    .await
    .unwrap();

    let shadow_df = pop_remote(&repo, "m-shadow").await;
    let orphan_df = pop_remote(&repo, "m-orphan").await;
    repo.mark_drive_file_orphaned(orphan_df.id, "trash failed")
        .await
        .unwrap();

    // A second slot (own winner) plus a second loser on the first winner, and
    // shadowed/orphaned rows on a drive that is disabled at query time.
    let other = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: movie_item(680, "Pulp Fiction"),
            episode: None,
            drive_file: DriveFileUpsert {
                drive_id: "pan115-main".into(),
                remote_file_id: "m-win-2".into(),
                parent_remote_file_id: None,
                file_name: "Pulp.Fiction.2160p.mkv".into(),
                remote_path:
                    "/Media/电影/欧美/Pulp Fiction (1994) {tmdb-680}/Pulp.Fiction.2160p.mkv".into(),
                is_dir: false,
                size: 9_000,
                hash: None,
                provider_meta_json: None,
            },
            library_file: video_meta(
                "电影/欧美/Pulp Fiction (1994) {tmdb-680}/Pulp.Fiction.2160p.mkv",
                "Pulp.Fiction.2160p.mkv",
            ),
        })
        .await
        .unwrap();
    let other_item_id = other.record.media_item.id;
    let other_lf_id = other.record.library_file.id;

    repo.reconcile_drive_inventory(
        "pan123-main",
        &[
            DriveFileUpsert {
                drive_id: "pan123-main".into(),
                remote_file_id: "m-shadow-2".into(),
                parent_remote_file_id: None,
                file_name: "Inception.720p.mkv".into(),
                remote_path: "/Media/电影/欧美/Inception (2010) {tmdb-27205}/Inception.720p.mkv"
                    .into(),
                is_dir: false,
                size: 1_000,
                hash: None,
                provider_meta_json: None,
            },
            DriveFileUpsert {
                drive_id: "pan123-main".into(),
                remote_file_id: "m-shadow-other".into(),
                parent_remote_file_id: None,
                file_name: "Pulp.Fiction.1080p.mkv".into(),
                remote_path:
                    "/Media/电影/欧美/Pulp Fiction (1994) {tmdb-680}/Pulp.Fiction.1080p.mkv".into(),
                is_dir: false,
                size: 3_000,
                hash: None,
                provider_meta_json: None,
            },
        ],
        1,
    )
    .await
    .unwrap();
    let shadow_df_2 = pop_remote(&repo, "m-shadow-2").await;
    let shadow_other_df = pop_remote(&repo, "m-shadow-other").await;

    repo.reconcile_drive_inventory(
        "pan115-off",
        &[
            DriveFileUpsert {
                drive_id: "pan115-off".into(),
                remote_file_id: "off-shadow".into(),
                parent_remote_file_id: None,
                file_name: "Inception.480p.mkv".into(),
                remote_path: "/Media/电影/欧美/Inception (2010) {tmdb-27205}/Inception.480p.mkv"
                    .into(),
                is_dir: false,
                size: 500,
                hash: None,
                provider_meta_json: None,
            },
            DriveFileUpsert {
                drive_id: "pan115-off".into(),
                remote_file_id: "off-orphan".into(),
                parent_remote_file_id: None,
                file_name: "Inception.360p.mkv".into(),
                remote_path: "/Media/电影/欧美/Inception (2010) {tmdb-27205}/Inception.360p.mkv"
                    .into(),
                is_dir: false,
                size: 300,
                hash: None,
                provider_meta_json: None,
            },
        ],
        1,
    )
    .await
    .unwrap();
    let off_shadow_df = pop_remote(&repo, "off-shadow").await;
    let off_orphan_df = pop_remote(&repo, "off-orphan").await;
    repo.mark_drive_file_orphaned(off_orphan_df.id, "trash failed")
        .await
        .unwrap();

    repo.sync_drive_file_anomaly_links(
        &[
            ShadowedDriveFileLink {
                drive_file_id: shadow_df.id,
                shadowed_by_library_file_id: winner_lf_id,
                media_item_id: item_id,
            },
            ShadowedDriveFileLink {
                drive_file_id: shadow_df_2.id,
                shadowed_by_library_file_id: winner_lf_id,
                media_item_id: item_id,
            },
            ShadowedDriveFileLink {
                drive_file_id: shadow_other_df.id,
                shadowed_by_library_file_id: other_lf_id,
                media_item_id: other_item_id,
            },
            ShadowedDriveFileLink {
                drive_file_id: off_shadow_df.id,
                shadowed_by_library_file_id: winner_lf_id,
                media_item_id: item_id,
            },
        ],
        &[
            OrphanMediaItemLink {
                drive_file_id: orphan_df.id,
                media_item_id: Some(item_id),
            },
            OrphanMediaItemLink {
                drive_file_id: off_orphan_df.id,
                media_item_id: Some(item_id),
            },
        ],
    )
    .await
    .unwrap();

    let enabled: HashSet<String> = ["pan115-main", "pan123-main"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    let counts = repo.get_persisted_anomaly_counts(&enabled).await.unwrap();
    // Disabled-drive rows are excluded from every count.
    assert_eq!(counts.shadowed_file_count, 3);
    assert_eq!(counts.orphaned_file_count, 1);
    // Two winners, even though the first slot has two losing files.
    assert_eq!(counts.conflict_group_count, 2);
    assert_eq!(counts.shadowed_by_item.get(&item_id), Some(&2));
    assert_eq!(counts.shadowed_by_item.get(&other_item_id), Some(&1));
    assert_eq!(counts.orphaned_by_item.get(&item_id), Some(&1));

    let mut all_drives = enabled.clone();
    all_drives.insert("pan115-off".to_owned());
    let all = repo
        .get_persisted_anomaly_counts(&all_drives)
        .await
        .unwrap();
    assert_eq!(all.shadowed_file_count, 4);
    assert_eq!(all.orphaned_file_count, 2);
    assert_eq!(all.conflict_group_count, 2);
    assert_eq!(all.shadowed_by_item.get(&item_id), Some(&3));

    let none = repo
        .get_persisted_anomaly_counts(&HashSet::new())
        .await
        .unwrap();
    assert_eq!(none, PersistedAnomalyCounts::default());
    // The unfiltered total keeps counting the disabled-drive orphan.
    assert_eq!(repo.count_orphaned_drive_files().await.unwrap(), 2);

    // The shadowed-file list itself stays unfiltered by drive.
    let shadowed_all = repo.list_shadowed_drive_files().await.unwrap();
    assert_eq!(shadowed_all.len(), 4);
    let first = shadowed_all
        .iter()
        .find(|row| row.drive_file.id == shadow_df.id)
        .unwrap();
    assert_eq!(first.winner.library_file.id, winner_lf_id);

    let shadowed_for_item = repo
        .list_shadowed_drive_files_for_media_item(item_id)
        .await
        .unwrap();
    // Per-item lists span every drive, including the disabled one.
    assert_eq!(shadowed_for_item.len(), 3);
    assert!(shadowed_for_item.iter().any(|df| df.id == shadow_df.id));
    assert!(shadowed_for_item.iter().any(|df| df.id == off_shadow_df.id));

    let orphans_for_item = repo
        .list_orphaned_drive_files_for_media_item(item_id)
        .await
        .unwrap();
    assert_eq!(orphans_for_item.len(), 2);
    assert!(orphans_for_item.iter().any(|df| df.id == orphan_df.id));

    let hydrated = repo.find_media_items_by_ids(&[item_id]).await.unwrap();
    assert_eq!(hydrated.len(), 1);
    assert_eq!(hydrated[0].id, item_id);

    // Deleting the winner library_file must clear shadowed links on the losing drive_file.
    repo.delete_library_file(winner_lf_id).await.unwrap();
    let refreshed_shadow = repo
        .get_drive_file_by_id(shadow_df.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(refreshed_shadow.shadowed_by_library_file_id, None);
    assert_eq!(refreshed_shadow.media_item_id, None);
    let counts_after = repo
        .get_persisted_anomaly_counts(&all_drives)
        .await
        .unwrap();
    assert_eq!(counts_after.shadowed_file_count, 1);
    assert_eq!(counts_after.conflict_group_count, 1);
    assert_eq!(counts_after.orphaned_file_count, 2);
    assert_eq!(counts_after.shadowed_by_item.get(&item_id), None);
}
