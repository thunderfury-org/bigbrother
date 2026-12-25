use bigbrother_domain::{
    drive::DriveProviderKind,
    import_record::{ImportSource, ImportSourceKind},
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportRouteContext {
    pub share_provider: Option<DriveProviderKind>,
    pub share_url: Option<String>,
}

impl ImportRouteContext {
    pub fn hash_only() -> Self {
        Self::default()
    }

    pub fn for_share(provider: DriveProviderKind, share_url: impl Into<String>) -> Self {
        Self {
            share_provider: Some(provider),
            share_url: Some(share_url.into()),
        }
    }

    pub fn from_import_source(source: &ImportSource) -> Self {
        match source.kind {
            ImportSourceKind::Pan123 => Self::for_share(DriveProviderKind::Pan123, &source.raw),
            ImportSourceKind::Pan115 => Self::for_share(DriveProviderKind::Pan115, &source.raw),
            ImportSourceKind::Quark => Self::for_share(DriveProviderKind::Quark, &source.raw),
            ImportSourceKind::FileIndex | ImportSourceKind::Telegram | ImportSourceKind::Other => {
                Self::hash_only()
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportedMedia {
    Movie {
        title: String,
        year: String,
        size: u64,
        cost: std::time::Duration,
        has_failed: bool,
    },
    Tv {
        name: String,
        year: String,
        season: u32,
        episodes: Vec<u32>,
        missing_episodes: Vec<u32>,
        max_episode_number: u32,
        total_size: u64,
        number_of_episodes: u32,
        cost: std::time::Duration,
        has_failed: bool,
        failed_episodes: Vec<u32>,
    },
    Skipped {
        count: usize,
        files: Vec<String>,
    },
}
