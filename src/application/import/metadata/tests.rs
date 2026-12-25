use crate::application::import::metadata::MetadataLookup;
use bigbrother_domain::share::{FileHash, RawFile};

fn raw_file(name: &str, path: &str) -> RawFile {
    RawFile {
        id: None,
        source_file_token: None,
        name: name.to_string(),
        hash: FileHash::Md5("hash".to_string()),
        size: 1,
        path: path.to_string(),
    }
}

#[test]
fn build_media_files_filters_unknown_files() {
    let lookup = MetadataLookup::default();

    let media_files = lookup.build_media_files(
        vec![
            raw_file("Movie.2020.1080p.mkv", ""),
            raw_file("notes.txt", ""),
        ],
        Vec::new(),
    );

    assert_eq!(media_files.len(), 1);
    assert_eq!(media_files[0].video.name, "Movie.2020.1080p.mkv");
}

#[test]
fn build_media_files_groups_subtitles_after_metadata_lookup() {
    let lookup = MetadataLookup::default();

    let media_files = lookup.build_media_files(
        vec![
            raw_file("Show.S01E01.mkv", "/Show"),
            raw_file("Show.S01E01.zh.srt", "/Show"),
        ],
        Vec::new(),
    );

    assert_eq!(media_files.len(), 1);
    assert_eq!(media_files[0].subtitles.len(), 1);
    assert_eq!(media_files[0].subtitles[0].name, "Show.S01E01.zh.srt");
}

#[test]
fn parse_media_metadata_keeps_movie_audio_channels_out_of_tv_path_merge() {
    let lookup = MetadataLookup::default();

    let metadata = lookup.parse_media_metadata(
        "The.Hobbit.An.Unexpected.Journey.2012.EXTENDED.2160p.BluRay.REMUX.HDR.DV.HEVC.DTS-HD.MA.TrueHD.7.1.Atmos.mkv",
        "/Library/Season 1",
    );

    assert!(!metadata.is_tv_episode());
    assert_eq!(metadata.season_number, None);
    assert_eq!(metadata.episode_number, None);
}

#[test]
fn parse_media_metadata_uses_tv_path_merge_only_for_explicit_tv_episode() {
    let lookup = MetadataLookup::default();

    let metadata = lookup.parse_media_metadata("Show.S01E01.1080p.WEB-DL.mkv", "/Library/Show");

    assert!(metadata.is_tv_episode());
    assert_eq!(metadata.season_number, Some(1));
    assert_eq!(metadata.episode_number, Some(1));
}

#[test]
fn parse_media_metadata_extracts_title_from_cas_context_path() {
    let lookup = MetadataLookup::default();

    let metadata = lookup.parse_media_metadata(
        "S01E01.mp4",
        "The Epoch of Miyu.2026.S01E01.2160P.SDR.25fps.AVC.DDP 5.1@HiveWeb.mp4",
    );

    assert!(metadata.is_tv_episode());
    assert_eq!(metadata.year, "2026");
    assert!(
        metadata
            .titles
            .iter()
            .any(|title| title.title == "The Epoch of Miyu")
    );
}

#[test]
fn parse_media_metadata_cleans_complete_season_and_lpcm_audio_tags() {
    let lookup = MetadataLookup::default();

    let metadata = lookup.parse_media_metadata(
        "Spy.in.the.Wild.S02E01.2020.BluRay.1080p.LPCM2.0.2Audio.x265.10bit-BlackTV.mkv",
        "/荒野间谍 第二季[全4集][国英多音轨+简繁英字幕].Spy.in.the.Wild.S02.2020.BluRay.1080p.LPCM2.0.2Audio.x265.10bit-BlackTV",
    );

    assert!(metadata.is_tv_episode());
    assert_eq!(metadata.season_number, Some(2));
    assert_eq!(metadata.episode_number, Some(1));
    assert_eq!(metadata.year, "2020");
    assert_eq!(metadata.resolution, "1080p");
    assert_eq!(metadata.quality, "BluRay");
    assert_eq!(metadata.video_codec, "H265");
    assert_eq!(metadata.audio_codec, "LPCM.2.0");
    assert_eq!(metadata.release_group, "BlackTV");

    let title_texts: Vec<&str> = metadata.titles.iter().map(|t| t.title.as_str()).collect();
    assert!(
        title_texts.contains(&"Spy in the Wild"),
        "titles: {title_texts:?}"
    );
    assert!(title_texts.contains(&"荒野间谍"), "titles: {title_texts:?}");
    assert!(
        !title_texts.iter().any(|t| t.contains("全4集")),
        "titles: {title_texts:?}"
    );
    assert!(
        !title_texts.iter().any(|t| t.contains("LPCM")),
        "titles: {title_texts:?}"
    );
    assert!(
        !title_texts.iter().any(|t| t.contains("Audio")),
        "titles: {title_texts:?}"
    );
}
