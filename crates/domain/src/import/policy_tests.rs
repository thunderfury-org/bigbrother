use crate::{
    import::{inner::MediaFile, model::Genre, model::Season, model::TvDetail},
    media::{FileType, Metadata},
    share::{FileHash, RawFile},
};

use super::*;

fn create_mock_media_file(size: u64) -> MediaFile {
    MediaFile {
        metadata: Box::new(Metadata::default()),
        video: RawFile {
            id: None,
            source_file_token: None,
            name: "test.mkv".to_string(),
            hash: FileHash::Md5("hash".to_string()),
            size,
            path: "/path".to_string(),
        },
        subtitles: Vec::new(),
        descriptions: Vec::new(),
    }
}

fn create_media_file_with_metadata(name: &str, metadata: Metadata) -> MediaFile {
    MediaFile {
        metadata: Box::new(metadata),
        video: RawFile {
            id: None,
            source_file_token: None,
            name: name.to_string(),
            hash: FileHash::Md5("hash".to_string()),
            size: 1000,
            path: "/path".to_string(),
        },
        subtitles: Vec::new(),
        descriptions: Vec::new(),
    }
}

#[test]
fn test_format_video_file_name_already_has_prefix() {
    let prefix = "The Matrix.1999.";
    let file = create_media_file_with_metadata(
        "The Matrix.1999.BluRay.1080p.mkv",
        Metadata {
            extension: ".mkv".to_string(),
            resolution: "1080p".to_string(),
            quality: "BluRay".to_string(),
            ..Default::default()
        },
    );
    let result = format_video_file_name(prefix, &file);
    assert_eq!(result, "The Matrix.1999.BluRay.1080p.mkv");
}

#[test]
fn test_format_video_file_name_with_all_metadata() {
    let prefix = "Breaking Bad.2008.S01E01.";
    let file = create_media_file_with_metadata(
        "original_name.mkv",
        Metadata {
            extension: ".mkv".to_string(),
            resolution: "2160p".to_string(),
            frame_rate: "60fps".to_string(),
            quality: "WEB-DL".to_string(),
            hdr: "HDR10".to_string(),
            video_codec: "H265".to_string(),
            audio_codec: "DTS".to_string(),
            release_group: "RARBG".to_string(),
            ..Default::default()
        },
    );
    let result = format_video_file_name(prefix, &file);
    assert_eq!(
        result,
        "Breaking Bad.2008.S01E01.2160p.60fps.WEB-DL.HDR10.H265.DTS-RARBG.mkv"
    );
}

#[test]
fn test_format_video_file_name_no_release_group() {
    let prefix = "Inception.2010.";
    let file = create_media_file_with_metadata(
        "original.mp4",
        Metadata {
            extension: ".mp4".to_string(),
            resolution: "1080p".to_string(),
            frame_rate: "24fps".to_string(),
            quality: "BluRay".to_string(),
            video_codec: "H264".to_string(),
            audio_codec: "AAC".to_string(),
            ..Default::default()
        },
    );
    let result = format_video_file_name(prefix, &file);
    assert_eq!(result, "Inception.2010.1080p.24fps.BluRay.H264.AAC.mp4");
}

#[test]
fn test_format_video_file_name_minimal_metadata() {
    let prefix = "Movie.2020.";
    let file = create_media_file_with_metadata(
        "file.mkv",
        Metadata {
            extension: ".mkv".to_string(),
            resolution: "720p".to_string(),
            ..Default::default()
        },
    );
    let result = format_video_file_name(prefix, &file);
    assert_eq!(result, "Movie.2020.720p.mkv");
}

#[test]
fn test_format_video_file_name_no_metadata() {
    let prefix = "Show.2021.";
    let file = create_media_file_with_metadata(
        "video.avi",
        Metadata {
            extension: ".avi".to_string(),
            ..Default::default()
        },
    );
    let result = format_video_file_name(prefix, &file);
    assert_eq!(result, "Show.2021.avi");
}

#[test]
fn test_format_video_file_name_hdr_variants() {
    let prefix = "HDR Movie.2022.";
    let file = create_media_file_with_metadata(
        "original.mkv",
        Metadata {
            extension: ".mkv".to_string(),
            resolution: "2160p".to_string(),
            quality: "WEB-DL".to_string(),
            hdr: "HDR10+".to_string(),
            video_codec: "H265".to_string(),
            release_group: "NTb".to_string(),
            ..Default::default()
        },
    );
    let result = format_video_file_name(prefix, &file);
    assert_eq!(result, "HDR Movie.2022.2160p.WEB-DL.HDR10+.H265-NTb.mkv");

    let file_dv = create_media_file_with_metadata(
        "original.mkv",
        Metadata {
            extension: ".mkv".to_string(),
            resolution: "2160p".to_string(),
            quality: "BluRay".to_string(),
            hdr: "DV".to_string(),
            video_codec: "H265".to_string(),
            audio_codec: "Atmos".to_string(),
            release_group: "GROUP".to_string(),
            ..Default::default()
        },
    );
    let result_dv = format_video_file_name(prefix, &file_dv);
    assert_eq!(
        result_dv,
        "HDR Movie.2022.2160p.BluRay.DV.H265.Atmos-GROUP.mkv"
    );
}

#[test]
fn test_format_video_file_name_special_characters_in_prefix() {
    let prefix = "Star Wars: Episode IV.1977.";
    let file = create_media_file_with_metadata(
        "file.mkv",
        Metadata {
            extension: ".mkv".to_string(),
            resolution: "1080p".to_string(),
            quality: "BluRay".to_string(),
            video_codec: "H264".to_string(),
            release_group: "YTS".to_string(),
            ..Default::default()
        },
    );
    let result = format_video_file_name(prefix, &file);
    assert_eq!(
        result,
        "Star Wars: Episode IV.1977.1080p.BluRay.H264-YTS.mkv"
    );
}

#[test]
fn test_format_video_file_name_partial_metadata() {
    let prefix = "Series.2023.S02E05.";
    let file = create_media_file_with_metadata(
        "ep.mkv",
        Metadata {
            extension: ".mkv".to_string(),
            frame_rate: "30fps".to_string(),
            video_codec: "H264".to_string(),
            release_group: "AMZN".to_string(),
            ..Default::default()
        },
    );
    let result = format_video_file_name(prefix, &file);
    assert_eq!(result, "Series.2023.S02E05.30fps.H264-AMZN.mkv");
}

#[test]
fn test_format_video_file_name_different_extensions() {
    let prefix = "Video.2024.";

    let file_mp4 = create_media_file_with_metadata(
        "file.mp4",
        Metadata {
            extension: ".mp4".to_string(),
            resolution: "1080p".to_string(),
            ..Default::default()
        },
    );
    assert_eq!(
        format_video_file_name(prefix, &file_mp4),
        "Video.2024.1080p.mp4"
    );

    let file_avi = create_media_file_with_metadata(
        "file.avi",
        Metadata {
            extension: ".avi".to_string(),
            resolution: "720p".to_string(),
            ..Default::default()
        },
    );
    assert_eq!(
        format_video_file_name(prefix, &file_avi),
        "Video.2024.720p.avi"
    );

    let file_webm = create_media_file_with_metadata(
        "file.webm",
        Metadata {
            extension: ".webm".to_string(),
            resolution: "480p".to_string(),
            ..Default::default()
        },
    );
    assert_eq!(
        format_video_file_name(prefix, &file_webm),
        "Video.2024.480p.webm"
    );
}

#[test]
fn test_need_overwrite_existing_files() {
    let existing_files_1 = vec![create_mock_media_file(100), create_mock_media_file(200)];
    let new_file_1 = create_mock_media_file(300);
    assert!(need_overwrite_existing_files(
        &existing_files_1,
        &new_file_1
    ));

    let existing_files_2 = vec![create_mock_media_file(100), create_mock_media_file(200)];
    let new_file_2 = create_mock_media_file(50);
    assert!(!need_overwrite_existing_files(
        &existing_files_2,
        &new_file_2
    ));

    let existing_files_3 = vec![create_mock_media_file(100), create_mock_media_file(200)];
    let new_file_3 = create_mock_media_file(200);
    assert!(!need_overwrite_existing_files(
        &existing_files_3,
        &new_file_3
    ));

    let existing_files_4 = vec![];
    let new_file_4 = create_mock_media_file(100);
    assert!(need_overwrite_existing_files(
        &existing_files_4,
        &new_file_4
    ));
}

#[test]
fn test_should_skip_existing_media_only_when_existing_is_not_smaller() {
    let incoming = create_mock_media_file(100);
    let smaller_existing = vec![create_mock_media_file(99)];
    let larger_existing = vec![create_mock_media_file(101)];

    assert!(!should_skip_existing_media(&[], &incoming));
    assert!(!should_skip_existing_media(&smaller_existing, &incoming));
    assert!(should_skip_existing_media(&larger_existing, &incoming));
}

#[test]
fn test_collect_replaced_media_files_returns_empty_without_saved_filename() {
    let existing_files = vec![create_mock_media_file(100), create_mock_media_file(200)];

    let files = collect_replaced_media_files(&existing_files, &None);

    assert!(files.is_empty());
}

#[test]
fn test_collect_replaced_media_files_excludes_saved_filename() {
    let existing_files = vec![
        create_media_file_with_metadata("kept.mkv", Metadata::default()),
        create_media_file_with_metadata("old1.mkv", Metadata::default()),
        create_media_file_with_metadata("old2.mkv", Metadata::default()),
    ];

    let files = collect_replaced_media_files(&existing_files, &Some("kept.mkv".to_string()));

    assert_eq!(files.len(), 2);
    assert_eq!(files[0].video.name, "old1.mkv");
    assert_eq!(files[1].video.name, "old2.mkv");
}

#[test]
fn test_select_largest_media_file_returns_largest() {
    let small = create_mock_media_file(100);
    let large = create_mock_media_file(300);
    let medium = create_mock_media_file(200);
    let media_files = vec![&small, &large, &medium];

    let selected = select_largest_media_file(&media_files, "movie test").unwrap();

    assert_eq!(selected.video.size, 300);
}

#[test]
fn test_select_largest_media_file_errors_on_empty_input() {
    let media_files: Vec<&MediaFile> = Vec::new();

    let error = select_largest_media_file(&media_files, "movie test").unwrap_err();

    assert!(
        error
            .to_string()
            .contains("no video file found when transfer movie test")
    );
}

fn create_raw_file(name: &str) -> RawFile {
    RawFile {
        id: None,
        source_file_token: None,
        name: name.to_string(),
        hash: FileHash::Md5("test".to_string()),
        size: 1024,
        path: format!("/test/{}", name),
    }
}

fn create_video_metadata() -> Box<Metadata> {
    Box::new(Metadata {
        file_type: FileType::Video,
        ..Default::default()
    })
}

fn create_subtitle_metadata() -> Box<Metadata> {
    Box::new(Metadata {
        file_type: FileType::Subtitle,
        ..Default::default()
    })
}

fn create_tv_detail(number_of_seasons: u32) -> TvDetail {
    TvDetail {
        id: 1,
        name: "Test Show".to_string(),
        first_air_date: "2024-01-01".to_string(),
        number_of_episodes: 10,
        number_of_seasons,
        origin_country: vec![],
        original_language: "en".to_string(),
        original_name: "Test Show".to_string(),
        genres: vec![Genre {
            id: 1,
            name: "Drama".to_string(),
        }],
        seasons: vec![Season {
            id: 1,
            name: "Season 1".to_string(),
            episode_count: 10,
            season_number: 1,
        }],
    }
}

fn create_tv_media_file(
    file_name: &str,
    season_number: Option<u32>,
    episode_number: Option<u32>,
) -> MediaFile {
    MediaFile {
        metadata: Box::new(Metadata {
            file_type: FileType::Video,
            season_number,
            episode_number,
            extension: ".mkv".to_string(),
            ..Default::default()
        }),
        video: create_raw_file(file_name),
        subtitles: Vec::new(),
        descriptions: Vec::new(),
    }
}

#[test]
fn test_group_empty_files() {
    let raw_files = vec![];
    let result = group_video_and_subtitle_files(raw_files, Vec::new());
    assert_eq!(result.len(), 0);
}

#[test]
fn test_group_no_video_files() {
    let raw_files = vec![
        (create_subtitle_metadata(), create_raw_file("sub1.srt")),
        (create_subtitle_metadata(), create_raw_file("sub2.srt")),
    ];
    let result = group_video_and_subtitle_files(raw_files, Vec::new());
    assert_eq!(result.len(), 0);
}

#[test]
fn test_group_only_video_files_no_subtitles() {
    let raw_files = vec![
        (create_video_metadata(), create_raw_file("video1.mp4")),
        (create_video_metadata(), create_raw_file("video2.mkv")),
    ];
    let result = group_video_and_subtitle_files(raw_files, Vec::new());
    assert_eq!(result.len(), 2);
    assert_eq!(result[0].subtitles.len(), 0);
    assert_eq!(result[1].subtitles.len(), 0);
}

#[test]
fn test_group_single_video_with_matching_subtitle() {
    let raw_files = vec![
        (create_video_metadata(), create_raw_file("movie.mp4")),
        (create_subtitle_metadata(), create_raw_file("movie.srt")),
    ];
    let result = group_video_and_subtitle_files(raw_files, Vec::new());
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].video.name, "movie.mp4");
    assert_eq!(result[0].subtitles.len(), 1);
    assert_eq!(result[0].subtitles[0].name, "movie.srt");
}

#[test]
fn test_group_video_with_multiple_subtitles() {
    let raw_files = vec![
        (create_video_metadata(), create_raw_file("movie.mp4")),
        (create_subtitle_metadata(), create_raw_file("movie.en.srt")),
        (create_subtitle_metadata(), create_raw_file("movie.zh.srt")),
    ];
    let result = group_video_and_subtitle_files(raw_files, Vec::new());
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].subtitles.len(), 2);
}

#[test]
fn test_group_multiple_videos_with_matching_subtitles() {
    let raw_files = vec![
        (create_video_metadata(), create_raw_file("video1.mp4")),
        (create_video_metadata(), create_raw_file("video2.mp4")),
        (create_subtitle_metadata(), create_raw_file("video1.srt")),
        (create_subtitle_metadata(), create_raw_file("video2.srt")),
    ];
    let result = group_video_and_subtitle_files(raw_files, Vec::new());
    assert_eq!(result.len(), 2);

    let video1_file = result
        .iter()
        .find(|f| f.video.name == "video1.mp4")
        .unwrap();
    let video2_file = result
        .iter()
        .find(|f| f.video.name == "video2.mp4")
        .unwrap();

    assert_eq!(video1_file.subtitles.len(), 1);
    assert_eq!(video1_file.subtitles[0].name, "video1.srt");
    assert_eq!(video2_file.subtitles.len(), 1);
    assert_eq!(video2_file.subtitles[0].name, "video2.srt");
}

#[test]
fn test_group_video_without_matching_subtitle() {
    let raw_files = vec![
        (create_video_metadata(), create_raw_file("video1.mp4")),
        (create_subtitle_metadata(), create_raw_file("different.srt")),
    ];
    let result = group_video_and_subtitle_files(raw_files, Vec::new());
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].subtitles.len(), 0);
}

#[test]
fn test_group_subtitle_matches_by_prefix() {
    let raw_files = vec![
        (create_video_metadata(), create_raw_file("movie.mp4")),
        (
            create_subtitle_metadata(),
            create_raw_file("movie.en.forced.srt"),
        ),
    ];
    let result = group_video_and_subtitle_files(raw_files, Vec::new());
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].subtitles.len(), 1);
}

#[test]
fn test_group_video_without_extension() {
    let raw_files = vec![
        (create_video_metadata(), create_raw_file("videofile")),
        (create_subtitle_metadata(), create_raw_file("videofile.srt")),
    ];
    let result = group_video_and_subtitle_files(raw_files, Vec::new());
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].video.name, "videofile");
    assert_eq!(result[0].subtitles.len(), 1);
}

#[test]
fn test_group_complex_scenario() {
    let raw_files = vec![
        (create_video_metadata(), create_raw_file("movie1.mp4")),
        (create_video_metadata(), create_raw_file("movie2.mkv")),
        (create_video_metadata(), create_raw_file("movie3.avi")),
        (create_subtitle_metadata(), create_raw_file("movie1.en.srt")),
        (create_subtitle_metadata(), create_raw_file("movie1.zh.srt")),
        (create_subtitle_metadata(), create_raw_file("movie2.srt")),
        (create_subtitle_metadata(), create_raw_file("unmatched.srt")),
    ];
    let result = group_video_and_subtitle_files(raw_files, Vec::new());
    assert_eq!(result.len(), 3);

    let movie1 = result
        .iter()
        .find(|f| f.video.name == "movie1.mp4")
        .unwrap();
    let movie2 = result
        .iter()
        .find(|f| f.video.name == "movie2.mkv")
        .unwrap();
    let movie3 = result
        .iter()
        .find(|f| f.video.name == "movie3.avi")
        .unwrap();

    assert_eq!(movie1.subtitles.len(), 2);
    assert_eq!(movie2.subtitles.len(), 1);
    assert_eq!(movie3.subtitles.len(), 0);
}

#[test]
fn test_group_subtitle_matches_only_once() {
    let raw_files = vec![
        (create_video_metadata(), create_raw_file("movie.mp4")),
        (create_subtitle_metadata(), create_raw_file("movie.srt")),
    ];
    let result = group_video_and_subtitle_files(raw_files, Vec::new());
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].subtitles.len(), 1);
}

#[test]
fn test_resolve_tv_episode_slot_defaults_single_season_to_one() {
    let file = create_tv_media_file("show.s01e01.mkv", None, Some(1));
    let tv = create_tv_detail(1);

    let slot = resolve_tv_episode_slot(&file, &tv);

    assert_eq!(slot, Some((1, 1)));
}

#[test]
fn test_resolve_tv_episode_slot_rejects_missing_season_for_multi_season_show() {
    let file = create_tv_media_file("show.e01.mkv", None, Some(1));
    let tv = create_tv_detail(3);

    let slot = resolve_tv_episode_slot(&file, &tv);

    assert_eq!(slot, None);
}

#[test]
fn test_resolve_tv_episode_slot_rejects_missing_episode() {
    let file = create_tv_media_file("show.s01.mkv", Some(1), None);
    let tv = create_tv_detail(1);

    let slot = resolve_tv_episode_slot(&file, &tv);

    assert_eq!(slot, None);
}
