pub mod import_paths;
pub mod path_mapping;
pub mod strm;
pub mod sync_plan;

pub use strm::{
    StrmTarget, build_legacy_strm_url, build_media_file_strm_url,
    parse_strm_target_from_query_params, parse_strm_target_from_url,
};
// Interim ADR-0006 (#217): consumed by #218/#219 sync and import `.strm` verification.
#[cfg_attr(not(test), allow(unused_imports))]
pub use strm::parse_strm_target;

// Interim ADR-0006 (#215): consumed by runtime import/sync/playback services in #217-#220.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LibraryFileRole {
    Video,
    Subtitle,
}

impl LibraryFileRole {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Video => "video",
            Self::Subtitle => "subtitle",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "video" => Some(Self::Video),
            "subtitle" => Some(Self::Subtitle),
            _ => None,
        }
    }
}
