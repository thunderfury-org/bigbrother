use std::sync::Arc;

use sea_orm::{ConnectionTrait, DbBackend, Statement};

use super::*;
use crate::{
    application::ports::{
        CommitLibraryFileInput, DriveDirInput, DriveFileSyncState, DriveFileUpsert,
        EpisodeSlotInput, LibraryFileMetadataInput, MediaItemUpsert, MediaLibraryRepo,
    },
    domain::{library::LibraryFileRole, media::MediaType, share::FileHash},
    error::AppError,
    infrastructure::db::connect_in_memory_test_db,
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

    // Replaced drive file can be marked orphaned and listed, then deleted once cleaned up.
    repo.mark_drive_file_orphaned(old_df_id, "remote trash timed out")
        .await
        .unwrap();
    let orphans = repo
        .list_orphaned_drive_files(Some("pan115-main"))
        .await
        .unwrap();
    assert_eq!(orphans.len(), 1);
    assert_eq!(orphans[0].id, old_df_id);
    assert!(orphans[0].is_orphaned);
    assert_eq!(
        orphans[0].orphaned_reason.as_deref(),
        Some("remote trash timed out")
    );

    repo.delete_drive_file_by_id(old_df_id).await.unwrap();
    assert!(
        repo.list_orphaned_drive_files(None)
            .await
            .unwrap()
            .is_empty()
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
    let extra_df = repo
        .upsert_drive_files(&[DriveFileUpsert {
            drive_id: "quark-main".into(),
            remote_file_id: "q_2".into(),
            parent_remote_file_id: None,
            file_name: "MovieA.dup.mkv".into(),
            remote_path: "/Media/MovieA.dup.mkv".into(),
            is_dir: false,
            size: 2000,
            hash: None,
            provider_meta_json: None,
        }])
        .await
        .unwrap();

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
async fn rebind_library_file_switches_active_drive_file_and_returns_previous() {
    let (repo, _) = setup().await;

    let committed = repo
        .commit_library_file_binding(&CommitLibraryFileInput {
            media_item: movie_item(300, "Matrix"),
            episode: None,
            drive_file: DriveFileUpsert {
                drive_id: "pan123-main".into(),
                remote_file_id: "m1".into(),
                parent_remote_file_id: None,
                file_name: "Matrix.1999.mkv".into(),
                remote_path: "/Media/Matrix.1999.mkv".into(),
                is_dir: false,
                size: 5_000,
                hash: Some(FileHash::Md5("d".repeat(32))),
                provider_meta_json: None,
            },
            library_file: video_meta(
                "电影/欧美/Matrix (1999) {tmdb-300}/Matrix.1999.mkv",
                "Matrix.1999.mkv",
            ),
        })
        .await
        .unwrap();

    let new_df = repo
        .upsert_drive_files(&[DriveFileUpsert {
            drive_id: "quark-main".into(),
            remote_file_id: "q_matrix".into(),
            parent_remote_file_id: None,
            file_name: "Matrix.1999.4K.mkv".into(),
            remote_path: "/Quark/Matrix.1999.4K.mkv".into(),
            is_dir: false,
            size: 12_000,
            hash: Some(FileHash::Md5("e".repeat(32))),
            provider_meta_json: None,
        }])
        .await
        .unwrap()
        .pop()
        .unwrap();

    let old = repo
        .rebind_library_file(committed.record.library_file.id, new_df.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(old.id, committed.record.drive_file.id);

    let reloaded = repo
        .get_library_file_with_drive_file(committed.record.library_file.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reloaded.drive_file.id, new_df.id);
    assert_eq!(reloaded.drive_file.drive_id, "quark-main");
    assert_eq!(reloaded.library_file.size, 12_000);
}

#[tokio::test]
async fn find_drive_file_by_remote_id_and_has_any_drive_files() {
    let (repo, _) = setup().await;
    assert!(!repo.has_any_drive_files("pan123-main").await.unwrap());

    repo.upsert_drive_files(&[DriveFileUpsert {
        drive_id: "pan123-main".into(),
        remote_file_id: "12345678".into(),
        parent_remote_file_id: Some("0".into()),
        file_name: "Legacy.mkv".into(),
        remote_path: "/Media/Legacy.mkv".into(),
        is_dir: false,
        size: 777,
        hash: None,
        provider_meta_json: None,
    }])
    .await
    .unwrap();

    assert!(repo.has_any_drive_files("pan123-main").await.unwrap());
    assert!(!repo.has_any_drive_files("pan115-main").await.unwrap());

    let by_drive = repo
        .find_drive_file_by_remote_id("pan123-main", "12345678")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(by_drive.file_name, "Legacy.mkv");

    let any_drive = repo
        .find_drive_files_by_remote_id("12345678")
        .await
        .unwrap();
    assert_eq!(any_drive.len(), 1);
    assert_eq!(any_drive[0].drive_id, "pan123-main");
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

    let extra = repo
        .upsert_drive_files(&[DriveFileUpsert {
            drive_id: "pan123-main".into(),
            remote_file_id: "unbound_1".into(),
            parent_remote_file_id: None,
            file_name: "Extra.mkv".into(),
            remote_path: "/Media/Extra.mkv".into(),
            is_dir: false,
            size: 100,
            hash: None,
            provider_meta_json: None,
        }])
        .await
        .unwrap()
        .pop()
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
