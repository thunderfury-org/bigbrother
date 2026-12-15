use std::collections::BTreeMap;

use crate::domain::media::Metadata;
use crate::domain::share::RawFile;

use super::{MovieDetail, TvDetail};

/// 表示一个媒体文件，包含视频文件和字幕文件
#[derive(Debug, Clone)]
pub(crate) struct MediaFile {
    pub metadata: Box<Metadata>,
    pub video: RawFile,
    pub subtitles: Vec<RawFile>,
    pub descriptions: Vec<String>,
}

#[derive(Clone)]
pub(crate) enum Media {
    Movie {
        detail: MovieDetail,
        files: Vec<MediaFile>,
    },
    Tv {
        detail: TvDetail,
        /// (season, episode) -> files[]
        files: BTreeMap<u32, BTreeMap<u32, Vec<MediaFile>>>,
    },
}
