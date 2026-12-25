use bigbrother_domain::{import::inner::MediaFile, share::RawFile};

pub(in crate::application::import) fn renamed_subtitle_file_name(
    raw_file: &RawFile,
    source_video_name: &str,
    target_video_name: &str,
    extension: &str,
) -> String {
    raw_file.name.replace(
        source_video_name.trim_end_matches(extension),
        target_video_name.trim_end_matches(extension),
    )
}

pub(in crate::application::import) fn join_rel_path(rel_dir: &str, file_name: &str) -> String {
    let clean = rel_dir.trim_matches('/');
    if clean.is_empty() {
        file_name.to_owned()
    } else {
        format!("{clean}/{file_name}")
    }
}

pub(in crate::application::import) fn build_subtitle_transfer_plan<'a>(
    media_file: &'a MediaFile,
    video_file_name: &str,
) -> Vec<(&'a RawFile, String)> {
    media_file
        .subtitles
        .iter()
        .map(|subtitle| {
            (
                subtitle,
                renamed_subtitle_file_name(
                    subtitle,
                    &media_file.video.name,
                    video_file_name,
                    media_file.metadata.extension.as_str(),
                ),
            )
        })
        .collect()
}
