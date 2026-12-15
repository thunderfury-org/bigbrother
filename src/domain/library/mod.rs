pub mod import_paths;
pub mod path_mapping;
pub mod sync_plan;

// Interim ADR-0006 (#215): consumed by runtime import/sync/playback services in #217-#220.
#[cfg_attr(not(test), allow(dead_code))]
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

    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "video" => Some(Self::Video),
            "subtitle" => Some(Self::Subtitle),
            _ => None,
        }
    }
}
