pub mod import_paths;
pub mod media_path;
pub mod path_mapping;
pub mod strm;
pub mod sync_plan;

pub use strm::{
    StrmTarget, build_media_file_strm_url, parse_strm_target, parse_strm_target_from_query_params,
    parse_strm_target_from_url,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LibraryFileRole {
    Video,
    Subtitle,
}

impl LibraryFileRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Video => "video",
            Self::Subtitle => "subtitle",
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "video" => Some(Self::Video),
            "subtitle" => Some(Self::Subtitle),
            _ => None,
        }
    }
}
