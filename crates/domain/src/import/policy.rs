use std::collections::{BTreeMap, HashMap};

use tracing::info;

use super::{
    MovieDetail, TvDetail,
    inner::{Media, MediaFile},
};
use crate::error::{AppError, AppResult};
use crate::media::Metadata;
use crate::share::RawFile;

pub fn should_skip_existing_video_size(
    existing_video_sizes: impl IntoIterator<Item = u64>,
    incoming_size: u64,
) -> bool {
    existing_video_sizes
        .into_iter()
        .any(|size| size >= incoming_size)
}

#[cfg(any(test, feature = "test-support"))]
pub fn should_skip_existing_media(existing_files: &[MediaFile], media_file: &MediaFile) -> bool {
    !existing_files.is_empty() && !need_overwrite_existing_files(existing_files, media_file)
}

pub fn group_video_and_subtitle_files(
    raw_files: Vec<(Box<Metadata>, RawFile)>,
    descriptions: Vec<String>,
) -> Vec<MediaFile> {
    if raw_files.is_empty() {
        return Vec::new();
    }

    let (video_files, subtitle_files): (Vec<_>, Vec<_>) = raw_files
        .into_iter()
        .partition(|(metadata, _)| metadata.is_video());

    if video_files.is_empty() {
        return Vec::new();
    }

    if subtitle_files.is_empty() {
        return video_files
            .into_iter()
            .map(|(metadata, raw_file)| MediaFile {
                metadata,
                video: raw_file,
                subtitles: Vec::new(),
                descriptions: descriptions.clone(),
            })
            .collect();
    }

    let mut media_files_map: HashMap<String, MediaFile> = video_files
        .into_iter()
        .map(|(metadata, raw_file)| {
            let file_stem = match raw_file.name.rfind('.') {
                Some(i) => raw_file.name[..i].to_owned(),
                None => raw_file.name.to_owned(),
            };
            (
                file_stem,
                MediaFile {
                    metadata,
                    video: raw_file,
                    subtitles: Vec::new(),
                    descriptions: descriptions.clone(),
                },
            )
        })
        .collect();

    for (_, subtitle_file) in subtitle_files {
        for (file_stem, media_file) in &mut media_files_map {
            if subtitle_file.name.starts_with(file_stem) {
                media_file.subtitles.push(subtitle_file);
                break;
            }
        }
    }

    media_files_map.into_values().collect()
}

pub fn resolve_tv_episode_slot(file: &MediaFile, tv_info: &TvDetail) -> Option<(u32, u32)> {
    let season_number = match file.metadata.season_number {
        Some(season_number) => season_number,
        None => {
            if tv_info.number_of_seasons == 1 {
                1
            } else {
                info!(
                    "Multi season tv, but no season number found in file: {}",
                    file.video.name
                );
                return None;
            }
        }
    };

    let episode_number = match file.metadata.episode_number {
        Some(episode_number) => episode_number,
        None => {
            info!("No episode number found in file: {}", file.video.name);
            return None;
        }
    };

    Some((season_number, episode_number))
}

pub fn insert_tv_media(
    grouped_files: &mut HashMap<u32, Media>,
    tv_info: TvDetail,
    season_number: u32,
    episode_number: u32,
    file: MediaFile,
) {
    let entry = grouped_files
        .entry(tv_info.id)
        .or_insert_with(|| Media::Tv {
            detail: tv_info,
            files: BTreeMap::new(),
        });
    if let Media::Tv { files, .. } = entry {
        files
            .entry(season_number)
            .or_insert_with(BTreeMap::new)
            .entry(episode_number)
            .or_insert_with(Vec::new)
            .push(file);
    }
}

pub fn insert_movie_media(
    grouped_files: &mut HashMap<u32, Media>,
    movie_info: MovieDetail,
    file: MediaFile,
) {
    let entry = grouped_files
        .entry(movie_info.id)
        .or_insert_with(|| Media::Movie {
            detail: movie_info,
            files: Vec::new(),
        });
    if let Media::Movie { files, .. } = entry {
        files.push(file);
    }
}

pub fn format_video_file_name(name_prefix: &str, file: &MediaFile) -> String {
    if file.video.name.starts_with(name_prefix) {
        return file.video.name.to_owned();
    }

    let mut parts = vec![];
    if !file.metadata.resolution.is_empty() {
        parts.push(file.metadata.resolution.as_str());
    }
    if !file.metadata.frame_rate.is_empty() {
        parts.push(file.metadata.frame_rate.as_str());
    }
    if !file.metadata.quality.is_empty() {
        parts.push(file.metadata.quality.as_str());
    }
    if !file.metadata.hdr.is_empty() {
        parts.push(file.metadata.hdr.as_str());
    }
    if !file.metadata.video_codec.is_empty() {
        parts.push(file.metadata.video_codec.as_str());
    }
    if !file.metadata.audio_codec.is_empty() {
        parts.push(file.metadata.audio_codec.as_str());
    }

    let prefix = format!("{}{}", name_prefix, parts.join("."));
    if file.metadata.release_group.is_empty() {
        format!(
            "{}{}",
            prefix.trim_end_matches("."),
            file.metadata.extension
        )
    } else {
        format!(
            "{}-{}{}",
            prefix.trim_end_matches("."),
            file.metadata.release_group,
            file.metadata.extension
        )
    }
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn need_overwrite_existing_files(
    existing_files: &[MediaFile],
    media_file: &MediaFile,
) -> bool {
    existing_files
        .iter()
        .all(|file| file.video.size < media_file.video.size)
}

#[cfg(test)]
pub(crate) fn collect_replaced_media_files<'a>(
    existing_files: &'a [MediaFile],
    saved_filename: &Option<String>,
) -> Vec<&'a MediaFile> {
    let Some(saved_filename) = saved_filename else {
        return Vec::new();
    };

    existing_files
        .iter()
        .filter(|file| file.video.name != *saved_filename)
        .collect()
}

pub fn select_largest_media_file<'a>(
    media_files: &'a [&MediaFile],
    context: &str,
) -> AppResult<&'a MediaFile> {
    media_files
        .iter()
        .max_by(|a, b| a.video.size.cmp(&b.video.size))
        .copied()
        .ok_or_else(|| AppError::NotFound(format!("no video file found when transfer {}", context)))
}

#[cfg(test)]
#[path = "policy_tests.rs"]
mod tests;
