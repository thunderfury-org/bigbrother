use std::collections::HashMap;

use crate::domain::import::{inner::MediaFile, policy::collect_replaced_media_files};

pub(in crate::application::import) fn files_pending_cleanup<'a>(
    existing_files: Option<&'a [MediaFile]>,
    saved_filename: Option<&str>,
) -> Vec<&'a MediaFile> {
    let Some(existing_files) = existing_files else {
        return Vec::new();
    };
    let Some(saved_filename) = saved_filename else {
        return Vec::new();
    };

    collect_replaced_media_files(existing_files, &Some(saved_filename.to_string()))
}

pub(in crate::application::import) fn collect_library_file_ids(
    files: &[&MediaFile],
    existing_file_ids: &HashMap<String, String>,
) -> Vec<String> {
    let mut file_ids = Vec::new();

    for media_file in files {
        if let Some(id) = existing_file_ids
            .get(&media_file.video.name)
            .cloned()
            .or_else(|| media_file.video.id.map(|id| id.to_string()))
        {
            file_ids.push(id);
        }
        for subtitle in &media_file.subtitles {
            if let Some(id) = existing_file_ids
                .get(&subtitle.name)
                .cloned()
                .or_else(|| subtitle.id.map(|id| id.to_string()))
            {
                file_ids.push(id);
            }
        }
    }

    file_ids
}

pub(in crate::application::import) fn existing_season_dir_id<'a>(
    season_dir: &str,
    season_dir_ids: &'a HashMap<String, String>,
) -> Option<&'a str> {
    season_dir_ids.get(season_dir).map(String::as_str)
}
