use std::sync::LazyLock;

use regex::Regex;

use crate::domain::{
    library::{LibraryFileRole, path_mapping::normalize_remote_path},
    media::{FileType, MediaType, Metadata},
};

static FOLDER_TMDB_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\{?\btmdb(?:id)?[-=](\d+)\}?").unwrap());
static TRAILING_YEAR_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*[\(\[]?(19\d{2}|20\d{2})[\)\]]?\s*$").unwrap());

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LibrarySlotKey {
    Video {
        media_type: MediaType,
        tmdb_id: u32,
        season_episode: Option<(u32, u32)>,
    },
    Subtitle {
        media_type: MediaType,
        tmdb_id: u32,
        season_episode: Option<(u32, u32)>,
        logical_rel_path: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedMediaItemMeta {
    pub media_type: MediaType,
    pub tmdb_id: u32,
    pub title: String,
    pub year: Option<String>,
    pub category: Option<String>,
    pub subcategory: Option<String>,
    pub library_dir_rel_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedEpisodeSlotMeta {
    pub season_number: u32,
    pub season_rel_path: String,
    pub episode_number: u32,
    pub second_episode_number: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedLibraryDriveFile {
    pub logical_rel_path: String,
    pub slot_key: LibrarySlotKey,
    pub media_item: ParsedMediaItemMeta,
    pub episode: Option<ParsedEpisodeSlotMeta>,
    pub file_role: LibraryFileRole,
    pub subtitle_lang: Option<String>,
    pub file_name: String,
    pub extension: String,
    pub resolution: Option<String>,
    pub quality: Option<String>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub hdr: Option<String>,
    pub release_group: Option<String>,
}

pub fn relative_remote_path(drive_remote_root: &str, remote_path: &str) -> Option<String> {
    let root = normalize_remote_path(drive_remote_root);
    let path = normalize_remote_path(remote_path);
    if root == "/" {
        let rel = path.trim_start_matches('/');
        (!rel.is_empty()).then(|| rel.to_owned())
    } else if let Some(rest) = path.strip_prefix(&root) {
        let rel = rest.strip_prefix('/')?;
        (!rel.is_empty()).then(|| rel.to_owned())
    } else {
        None
    }
}

pub fn parse_library_drive_file(
    drive_remote_root: &str,
    remote_path: &str,
    file_name: &str,
) -> Option<ParsedLibraryDriveFile> {
    let logical_rel_path = relative_remote_path(drive_remote_root, remote_path)?;
    let meta = Metadata::parse(file_name);
    let file_role = match meta.file_type {
        FileType::Video => LibraryFileRole::Video,
        FileType::Subtitle => LibraryFileRole::Subtitle,
        FileType::Unknown => return None,
    };

    let segments: Vec<&str> = logical_rel_path.split('/').collect();
    if segments.is_empty() {
        return None;
    }
    let dir_segments = &segments[..segments.len() - 1];

    // Locate TMDB id from deepest directory folder upward, or fallback to filename.
    let mut tmdb_dir_idx: Option<usize> = None;
    let mut tmdb_id: Option<u32> = None;
    for (idx, seg) in dir_segments.iter().enumerate().rev() {
        if let Some(parsed) = extract_tmdb_id(seg) {
            tmdb_dir_idx = Some(idx);
            tmdb_id = Some(parsed);
            break;
        }
    }
    if tmdb_id.is_none() {
        tmdb_id = (!meta.tmdb_id.is_empty())
            .then(|| meta.tmdb_id.parse::<u32>().ok())
            .flatten()
            .filter(|id| *id > 0);
    }
    let tmdb_id = tmdb_id?;

    // Check subdirectories after the media item folder for a Season folder.
    let after_media_start = tmdb_dir_idx.map(|i| i + 1).unwrap_or(0);
    let mut season_dir_info: Option<(usize, u32)> = None;
    for (offset, seg) in dir_segments[after_media_start..].iter().enumerate() {
        let seg_meta = Metadata::parse(seg);
        if let Some(season) = seg_meta.season_number {
            season_dir_info = Some((after_media_start + offset, season));
            break;
        }
    }

    let category = match tmdb_dir_idx {
        Some(idx) if idx >= 1 => Some(dir_segments[0].to_owned()),
        _ => None,
    };
    let subcategory = match tmdb_dir_idx {
        Some(idx) if idx >= 2 => Some(dir_segments[1].to_owned()),
        _ => None,
    };
    let library_dir_rel_path = match tmdb_dir_idx {
        Some(idx) => dir_segments[..=idx].join("/"),
        None => dir_segments.join("/"),
    };

    let is_tv_category = category.as_deref().is_some_and(looks_like_tv_category);
    let is_tv = is_tv_category || season_dir_info.is_some() || meta.episode_number.is_some();
    let media_type = if is_tv {
        MediaType::Tv
    } else {
        MediaType::Movie
    };

    let episode = if media_type == MediaType::Tv {
        let episode_number = meta.episode_number?;
        let season_number = meta
            .season_number
            .or_else(|| season_dir_info.map(|(_, s)| s))
            .unwrap_or(1);
        let season_rel_path = match season_dir_info {
            Some((season_idx, _)) => dir_segments[..=season_idx].join("/"),
            None if library_dir_rel_path.is_empty() => format!("Season {season_number:02}"),
            None => format!("{library_dir_rel_path}/Season {season_number:02}"),
        };
        Some(ParsedEpisodeSlotMeta {
            season_number,
            season_rel_path,
            episode_number,
            second_episode_number: meta.second_episode_number,
        })
    } else {
        None
    };

    let (folder_title, folder_year) = tmdb_dir_idx
        .map(|idx| parse_title_and_year_from_folder(dir_segments[idx]))
        .unwrap_or((None, None));
    let title = folder_title
        .or_else(|| meta.titles.first().map(|t| t.title.clone()))
        .or_else(|| {
            non_empty_opt(
                file_name
                    .strip_suffix(&meta.extension)
                    .unwrap_or(file_name)
                    .to_owned(),
            )
        })
        .unwrap_or_else(|| format!("tmdb-{tmdb_id}"));
    let year = folder_year.or_else(|| non_empty_opt(meta.year.clone()));

    let season_episode = episode
        .as_ref()
        .map(|ep| (ep.season_number, ep.episode_number));
    let slot_key = match file_role {
        LibraryFileRole::Video => LibrarySlotKey::Video {
            media_type,
            tmdb_id,
            season_episode,
        },
        LibraryFileRole::Subtitle => LibrarySlotKey::Subtitle {
            media_type,
            tmdb_id,
            season_episode,
            logical_rel_path: logical_rel_path.clone(),
        },
    };

    let subtitle_lang = if file_role == LibraryFileRole::Subtitle {
        meta.subtitles.first().cloned()
    } else {
        None
    };

    Some(ParsedLibraryDriveFile {
        logical_rel_path,
        slot_key,
        media_item: ParsedMediaItemMeta {
            media_type,
            tmdb_id,
            title,
            year,
            category,
            subcategory,
            library_dir_rel_path,
        },
        episode,
        file_role,
        subtitle_lang,
        file_name: file_name.to_owned(),
        extension: meta.extension,
        resolution: non_empty_opt(meta.resolution),
        quality: non_empty_opt(meta.quality),
        video_codec: non_empty_opt(meta.video_codec),
        audio_codec: non_empty_opt(meta.audio_codec),
        hdr: non_empty_opt(meta.hdr),
        release_group: non_empty_opt(meta.release_group),
    })
}

fn extract_tmdb_id(segment: &str) -> Option<u32> {
    let caps = FOLDER_TMDB_RE.captures(segment)?;
    caps.get(1)?
        .as_str()
        .parse::<u32>()
        .ok()
        .filter(|id| *id > 0)
}

fn parse_title_and_year_from_folder(folder_name: &str) -> (Option<String>, Option<String>) {
    let without_tmdb = FOLDER_TMDB_RE.replace_all(folder_name, "");
    let trimmed = without_tmdb.trim();
    let year = TRAILING_YEAR_RE
        .captures(trimmed)
        .and_then(|caps| caps.get(1))
        .map(|m| m.as_str().to_owned());
    let title = TRAILING_YEAR_RE.replace(trimmed, "").trim().to_owned();
    (non_empty_opt(title), year)
}

fn looks_like_tv_category(category: &str) -> bool {
    matches!(
        category.trim().to_ascii_lowercase().as_str(),
        "电视剧" | "动漫" | "纪录片" | "综艺" | "tv" | "shows" | "series" | "anime"
    )
}

fn non_empty_opt(value: String) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_movie_and_subtitle_paths() {
        let video = parse_library_drive_file(
            "/Media",
            "/Media/电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.2160p.BluRay.H265.mkv",
            "Inception.2010.2160p.BluRay.H265.mkv",
        )
        .expect("movie video should parse");

        assert_eq!(
            video.logical_rel_path,
            "电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.2160p.BluRay.H265.mkv"
        );
        assert_eq!(
            video.slot_key,
            LibrarySlotKey::Video {
                media_type: MediaType::Movie,
                tmdb_id: 27205,
                season_episode: None,
            }
        );
        assert_eq!(video.media_item.title, "Inception");
        assert_eq!(video.media_item.year.as_deref(), Some("2010"));
        assert_eq!(video.media_item.category.as_deref(), Some("电影"));
        assert_eq!(video.media_item.subcategory.as_deref(), Some("欧美"));
        assert_eq!(
            video.media_item.library_dir_rel_path,
            "电影/欧美/Inception (2010) {tmdb-27205}"
        );
        assert_eq!(video.file_role, LibraryFileRole::Video);
        assert_eq!(video.extension, ".mkv");
        assert_eq!(video.resolution.as_deref(), Some("2160p"));

        let sub = parse_library_drive_file(
            "/Media",
            "/Media/电影/欧美/Inception (2010) {tmdb-27205}/Inception.2010.zh-Hans.srt",
            "Inception.2010.zh-Hans.srt",
        )
        .expect("movie subtitle should parse");

        assert_eq!(sub.file_role, LibraryFileRole::Subtitle);
        assert_eq!(sub.subtitle_lang.as_deref(), Some("zh-CN"));
        assert!(matches!(sub.slot_key, LibrarySlotKey::Subtitle { .. }));
    }

    #[test]
    fn parses_tv_episode_and_season_folder() {
        let ep = parse_library_drive_file(
            "/",
            "/动漫/日韩/进击的巨人 (2013) {tmdb-1429}/Season 01/Attack.on.Titan.S01E05.1080p.WEB-DL.mkv",
            "Attack.on.Titan.S01E05.1080p.WEB-DL.mkv",
        )
        .expect("tv episode should parse");

        assert_eq!(
            ep.slot_key,
            LibrarySlotKey::Video {
                media_type: MediaType::Tv,
                tmdb_id: 1429,
                season_episode: Some((1, 5)),
            }
        );
        assert_eq!(ep.media_item.title, "进击的巨人");
        assert_eq!(ep.media_item.year.as_deref(), Some("2013"));
        let episode = ep.episode.expect("episode slot");
        assert_eq!(episode.season_number, 1);
        assert_eq!(episode.episode_number, 5);
        assert_eq!(
            episode.season_rel_path,
            "动漫/日韩/进击的巨人 (2013) {tmdb-1429}/Season 01"
        );
    }

    #[test]
    fn skips_unidentifiable_or_non_media_files() {
        assert_eq!(
            parse_library_drive_file("/Media", "/Media/Movie.2024.mkv", "Movie.2024.mkv"),
            None
        );
        assert_eq!(
            parse_library_drive_file(
                "/Media",
                "/Media/电影/欧美/Inception (2010) {tmdb-27205}/poster.jpg",
                "poster.jpg"
            ),
            None
        );
        assert_eq!(
            parse_library_drive_file(
                "/Media",
                "/Media/电视剧/欧美/Show (2024) {tmdb-99}/Season 01/trailer.mkv",
                "trailer.mkv"
            ),
            None
        );
    }
}
