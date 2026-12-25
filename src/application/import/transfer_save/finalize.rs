use super::{ImportTargetMedia, TransferWorkflow};
use crate::application::import::library::join_remote_dir;
use crate::application::import::transfer_support::{join_rel_path, log_file_saved};
use crate::application::ports::{
    CommitLibraryFileInput, CommitLibraryFileResult, DriveFileUpsert, LibraryFileMetadataInput,
    LibraryMediaUpdateKind, RegisteredDrive,
};
use bigbrother_domain::error::AppResult;
use bigbrother_domain::import::inner::MediaFile;
use bigbrother_domain::library::LibraryFileRole;
use bigbrother_domain::media::Metadata;
use bigbrother_domain::share::RawFile;
use tracing::info;

impl TransferWorkflow {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn persist_and_finish_video_transfer(
        &self,
        drive: &RegisteredDrive,
        remote_dir: &str,
        rel_dir: &str,
        target: &ImportTargetMedia,
        media_file: &MediaFile,
        video_file_name: &str,
        remote_file_id: &str,
        provider_meta_json: Option<String>,
        parent_dir_id: &str,
    ) -> AppResult<(CommitLibraryFileResult, String)> {
        log_file_saved(video_file_name, remote_file_id);
        let logical_rel_path = join_rel_path(rel_dir, video_file_name);
        let remote_path = join_remote_dir(remote_dir, video_file_name);
        let commit_res = self
            .media_library
            .commit_library_file_binding(&CommitLibraryFileInput {
                media_item: target.media_item.clone(),
                episode: target.episode.clone(),
                drive_file: DriveFileUpsert {
                    drive_id: drive.drive_id.clone(),
                    remote_file_id: remote_file_id.to_owned(),
                    parent_remote_file_id: Some(parent_dir_id.to_owned()),
                    file_name: video_file_name.to_owned(),
                    remote_path,
                    is_dir: false,
                    size: media_file.video.size,
                    hash: media_file
                        .video
                        .hash
                        .has_value()
                        .then(|| media_file.video.hash.clone()),
                    provider_meta_json,
                },
                library_file: LibraryFileMetadataInput {
                    file_role: LibraryFileRole::Video,
                    subtitle_lang: None,
                    logical_rel_path: logical_rel_path.clone(),
                    file_name: video_file_name.to_owned(),
                    extension: media_file.metadata.extension.clone(),
                    resolution: non_empty_opt(&media_file.metadata.resolution),
                    quality: non_empty_opt(&media_file.metadata.quality),
                    video_codec: non_empty_opt(&media_file.metadata.video_codec),
                    audio_codec: non_empty_opt(&media_file.metadata.audio_codec),
                    hdr: non_empty_opt(&media_file.metadata.hdr),
                    release_group: non_empty_opt(&media_file.metadata.release_group),
                },
            })
            .await?;

        let local_file_path = self
            .local
            .write_media_file_strm(
                &logical_rel_path,
                &media_file.metadata.extension,
                commit_res.record.library_file.id,
            )
            .await?;
        info!("Strm file {} created", local_file_path);
        Ok((commit_res, local_file_path))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn persist_and_finish_subtitle_transfer(
        &self,
        drive: &RegisteredDrive,
        remote_dir: &str,
        rel_dir: &str,
        target: &ImportTargetMedia,
        subtitle: &RawFile,
        subtitle_file_name: &str,
        remote_file_id: &str,
        provider_meta_json: Option<String>,
        parent_dir_id: &str,
    ) -> AppResult<(CommitLibraryFileResult, String)> {
        log_file_saved(subtitle_file_name, remote_file_id);
        let logical_rel_path = join_rel_path(rel_dir, subtitle_file_name);
        let remote_path = join_remote_dir(remote_dir, subtitle_file_name);
        let local_file_path = self.local().local_path_for_rel(&logical_rel_path);
        drive
            .gateway
            .download_library_file(remote_file_id, local_file_path.as_str())
            .await?;

        let parsed = Metadata::parse(subtitle_file_name);
        let subtitle_lang = extract_subtitle_lang(subtitle_file_name, &subtitle.name, &parsed);
        let extension = if !parsed.extension.is_empty() {
            parsed.extension
        } else if let Some((_, ext)) = subtitle_file_name.rsplit_once('.') {
            format!(".{ext}")
        } else {
            String::new()
        };

        let commit_res = self
            .media_library
            .commit_library_file_binding(&CommitLibraryFileInput {
                media_item: target.media_item.clone(),
                episode: target.episode.clone(),
                drive_file: DriveFileUpsert {
                    drive_id: drive.drive_id.clone(),
                    remote_file_id: remote_file_id.to_owned(),
                    parent_remote_file_id: Some(parent_dir_id.to_owned()),
                    file_name: subtitle_file_name.to_owned(),
                    remote_path,
                    is_dir: false,
                    size: subtitle.size,
                    hash: subtitle.hash.has_value().then(|| subtitle.hash.clone()),
                    provider_meta_json,
                },
                library_file: LibraryFileMetadataInput {
                    file_role: LibraryFileRole::Subtitle,
                    subtitle_lang,
                    logical_rel_path,
                    file_name: subtitle_file_name.to_owned(),
                    extension,
                    resolution: None,
                    quality: None,
                    video_codec: None,
                    audio_codec: None,
                    hdr: None,
                    release_group: None,
                },
            })
            .await?;

        info!("Subtitle file {} downloaded", local_file_path);
        self.queue_library_update(local_file_path.clone(), LibraryMediaUpdateKind::Created)
            .await;
        Ok((commit_res, local_file_path))
    }
}

fn non_empty_opt(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn extract_subtitle_lang(
    file_name: &str,
    original_name: &str,
    parsed: &Metadata,
) -> Option<String> {
    if let Some(lang) = parsed.subtitles.first() {
        return Some(lang.clone());
    }
    if let Some(lang) = Metadata::parse(original_name).subtitles.first() {
        return Some(lang.clone());
    }

    let stem = if !parsed.extension.is_empty() {
        file_name
            .strip_suffix(&parsed.extension)
            .unwrap_or(file_name)
    } else if let Some((head, _)) = file_name.rsplit_once('.') {
        head
    } else {
        file_name
    };

    let (_, suffix) = stem.rsplit_once(['.', '_', '-'])?;
    match suffix.to_ascii_lowercase().as_str() {
        "zh" | "chi" | "zho" => Some("zh".to_owned()),
        "chs" | "sc" | "gb" | "zh-cn" | "zh-hans" => Some("zh-CN".to_owned()),
        "cht" | "tc" | "big5" | "zh-tw" | "zh-hant" => Some("zh-TW".to_owned()),
        "en" | "eng" => Some("en".to_owned()),
        "ja" | "jp" | "jpn" => Some("ja".to_owned()),
        "ko" | "kr" | "kor" => Some("ko".to_owned()),
        "fr" | "fre" | "fra" => Some("fr".to_owned()),
        "de" | "ger" | "deu" => Some("de".to_owned()),
        "es" | "spa" => Some("es".to_owned()),
        "ru" | "rus" => Some("ru".to_owned()),
        _ => None,
    }
}
