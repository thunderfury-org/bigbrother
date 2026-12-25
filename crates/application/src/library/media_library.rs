use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::Arc,
    time::Instant,
};

use chrono::{DateTime, Utc};
use url::Url;

use bigbrother_domain::{
    drive::DriveProviderKind,
    error::{AppError, AppResult},
    library::{
        LibraryFileRole, StrmTarget, build_media_file_strm_url,
        media_path::{parse_library_drive_file, relative_remote_path},
        path_mapping::SyncPathMapper,
    },
    media::MediaType,
};

use crate::{
    library::{
        delete_media::MediaDriveBadge,
        sync_strm::{MediaConflictCandidate, MediaSyncConflict, slot_key_from_existing_record},
    },
    playback::resolve_download_url::ResolveDownloadUrlService,
    ports::{
        DriveFileRecord, DriveFileSyncState, DriveRegistryHandle, LibraryFileWithDriveRecord,
        MediaItemRecord, MediaLibraryRepo, MediaSeasonRecord, ShadowedDriveFileWithWinner,
    },
};

const DEFAULT_PAGE_SIZE: u64 = 24;
const MAX_PAGE_SIZE: u64 = 100;
const DEFAULT_PROBE_USER_AGENT: &str = "BigBrother-Probe/1.0";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CatalogAnomalyFilter {
    #[default]
    All,
    Shadowed,
    Orphaned,
    Any,
}

impl CatalogAnomalyFilter {
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "all" => Some(Self::All),
            "shadowed" | "conflicts" => Some(Self::Shadowed),
            "orphaned" | "orphans" => Some(Self::Orphaned),
            "any" => Some(Self::Any),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CatalogSort {
    #[default]
    UpdatedDesc,
    TitleAsc,
    YearDesc,
    SizeDesc,
    FilesDesc,
}

impl CatalogSort {
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "updated_desc" => Some(Self::UpdatedDesc),
            "title_asc" => Some(Self::TitleAsc),
            "year_desc" => Some(Self::YearDesc),
            "size_desc" => Some(Self::SizeDesc),
            "files_desc" => Some(Self::FilesDesc),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CatalogQuery {
    pub keyword: Option<String>,
    pub media_type: Option<MediaType>,
    pub category: Option<String>,
    pub drive_id: Option<String>,
    pub anomaly: CatalogAnomalyFilter,
    pub sort: CatalogSort,
    pub page: u64,
    pub page_size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogSummaryCounts {
    pub total_items: u64,
    pub movie_count: u64,
    pub tv_count: u64,
    pub shadowed_item_count: u64,
    pub orphaned_item_count: u64,
    pub shadowed_file_count: u64,
    pub orphaned_file_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogItemSummary {
    pub media_item_id: i64,
    pub media_type: MediaType,
    pub tmdb_id: u32,
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<String>,
    pub category: Option<String>,
    pub subcategory: Option<String>,
    pub library_dir_rel_path: String,
    pub drives: Vec<MediaDriveBadge>,
    pub library_file_count: u64,
    pub season_count: u64,
    pub episode_count: u64,
    pub total_size: u64,
    pub resolutions: Vec<String>,
    pub video_codecs: Vec<String>,
    pub hdr_formats: Vec<String>,
    pub shadowed_count: u64,
    pub orphaned_count: u64,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogPage {
    pub items: Vec<CatalogItemSummary>,
    pub total: u64,
    pub page: u64,
    pub page_size: u64,
    pub total_pages: u64,
    pub categories: Vec<String>,
    pub summary: CatalogSummaryCounts,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShadowedDriveFileView {
    pub drive_file_id: i64,
    pub drive_id: String,
    pub drive_name: String,
    pub provider: Option<DriveProviderKind>,
    pub remote_file_id: String,
    pub remote_path: String,
    pub file_name: String,
    pub size: u64,
    pub updated_at: DateTime<Utc>,
    pub winner_library_file_id: i64,
    pub winner_drive_id: String,
    pub winner_drive_name: String,
    pub winner_remote_path: String,
    pub winner_size: u64,
    pub media_item_id: i64,
    pub media_type: MediaType,
    pub tmdb_id: u32,
    pub media_title: String,
    pub season_number: Option<u32>,
    pub episode_number: Option<u32>,
    pub file_role: LibraryFileRole,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrphanedDriveFileView {
    pub drive_file_id: i64,
    pub drive_id: String,
    pub drive_name: String,
    pub provider: Option<DriveProviderKind>,
    pub remote_file_id: String,
    pub remote_path: String,
    pub file_name: String,
    pub size: u64,
    pub orphaned_reason: Option<String>,
    pub updated_at: DateTime<Utc>,
    pub media_item_id: Option<i64>,
    pub media_type: Option<MediaType>,
    pub tmdb_id: Option<u32>,
    pub media_title: Option<String>,
    pub season_number: Option<u32>,
    pub episode_number: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryAnomaliesView {
    pub shadowed_files: Vec<ShadowedDriveFileView>,
    pub orphaned_files: Vec<OrphanedDriveFileView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncConflictSummary {
    pub conflicts: Vec<MediaSyncConflict>,
    pub shadowed_count: u64,
    pub orphan_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryFileDetailView {
    pub library_file_id: i64,
    pub file_role: LibraryFileRole,
    pub subtitle_lang: Option<String>,
    pub file_name: String,
    pub logical_rel_path: String,
    pub strm_rel_path: String,
    pub playback_url: Option<String>,
    pub extension: String,
    pub size: u64,
    pub resolution: Option<String>,
    pub quality: Option<String>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub hdr: Option<String>,
    pub release_group: Option<String>,
    pub drive_file_id: i64,
    pub drive_id: String,
    pub drive_name: String,
    pub provider: Option<DriveProviderKind>,
    pub remote_file_id: String,
    pub remote_path: String,
    pub sync_state: DriveFileSyncState,
    pub shadowed_files: Vec<ShadowedDriveFileView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaEpisodeDetailView {
    pub id: i64,
    pub season_number: u32,
    pub episode_number: u32,
    pub second_episode_number: Option<u32>,
    pub files: Vec<LibraryFileDetailView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaSeasonDetailView {
    pub season: MediaSeasonRecord,
    pub episodes: Vec<MediaEpisodeDetailView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaItemDetailView {
    pub item: MediaItemRecord,
    pub drives: Vec<MediaDriveBadge>,
    pub total_size: u64,
    pub movie_files: Vec<LibraryFileDetailView>,
    pub seasons: Vec<MediaSeasonDetailView>,
    pub orphaned_files: Vec<OrphanedDriveFileView>,
}

#[derive(Debug, Clone)]
pub struct PlaybackProbeResult {
    pub library_file_id: i64,
    pub ok: bool,
    pub latency_ms: u64,
    pub drive_id: String,
    pub drive_name: String,
    pub redacted_url: Option<String>,
    pub error: Option<AppError>,
}

#[derive(Clone)]
pub struct MediaLibraryWorkbenchService {
    repo: MediaLibraryRepo,
    drives: DriveRegistryHandle,
    resolver: Option<Arc<ResolveDownloadUrlService>>,
    local_path: String,
}

impl MediaLibraryWorkbenchService {
    pub fn new(
        repo: MediaLibraryRepo,
        drives: DriveRegistryHandle,
        resolver: Option<Arc<ResolveDownloadUrlService>>,
        local_path: impl Into<String>,
    ) -> Self {
        Self {
            repo,
            drives,
            resolver,
            local_path: local_path.into(),
        }
    }

    pub fn drives(&self) -> &DriveRegistryHandle {
        &self.drives
    }

    pub async fn get_sync_conflict_summary(&self) -> AppResult<SyncConflictSummary> {
        let enabled_ids: HashSet<String> = self
            .drives
            .list_enabled_drives()
            .into_iter()
            .map(|d| d.drive_id)
            .collect();
        let shadowed_rows = self.repo.list_shadowed_drive_files().await?;
        let orphan_count = self.repo.count_orphaned_drive_files().await?;

        let mut grouped: HashMap<i64, (LibraryFileWithDriveRecord, Vec<DriveFileRecord>)> =
            HashMap::new();
        let mut shadowed_count = 0u64;
        for row in shadowed_rows {
            if !enabled_ids.contains(&row.drive_file.drive_id) {
                continue;
            }
            shadowed_count += 1;
            grouped
                .entry(row.winner.library_file.id)
                .or_insert_with(|| (row.winner, Vec::new()))
                .1
                .push(row.drive_file);
        }

        let mut entries: Vec<_> = grouped.into_values().collect();
        entries.sort_by(|(a, _), (b, _)| {
            slot_key_from_existing_record(a)
                .cmp(&slot_key_from_existing_record(b))
                .then_with(|| a.library_file.id.cmp(&b.library_file.id))
        });

        let mut conflicts = Vec::with_capacity(entries.len());
        for (winner, mut losers) in entries {
            losers.sort_by_key(|df| df.id);
            let winner_badge = self.drive_badge(&winner.drive_file.drive_id);
            let winner_priority = self
                .drives
                .get_drive(&winner.drive_file.drive_id)
                .map_or(0, |d| d.priority);
            let mut candidates = Vec::with_capacity(losers.len() + 1);
            candidates.push(MediaConflictCandidate {
                drive_id: winner.drive_file.drive_id.clone(),
                drive_name: winner_badge.drive_name,
                drive_priority: winner_priority,
                remote_path: winner.drive_file.remote_path.clone(),
                size: winner.drive_file.size,
            });
            for loser in losers {
                let badge = self.drive_badge(&loser.drive_id);
                let priority = self
                    .drives
                    .get_drive(&loser.drive_id)
                    .map_or(0, |d| d.priority);
                candidates.push(MediaConflictCandidate {
                    drive_id: loser.drive_id,
                    drive_name: badge.drive_name,
                    drive_priority: priority,
                    remote_path: loser.remote_path,
                    size: loser.size,
                });
            }
            conflicts.push(MediaSyncConflict {
                media_type: winner.media_item.media_type,
                tmdb_id: winner.media_item.tmdb_id,
                season_number: winner.season_number,
                episode_number: winner.episode_number,
                file_role: winner.library_file.file_role,
                winner_drive_id: winner.drive_file.drive_id,
                winner_logical_rel_path: winner.library_file.logical_rel_path,
                winner_size: winner.drive_file.size,
                candidates,
            });
        }

        Ok(SyncConflictSummary {
            conflicts,
            shadowed_count,
            orphan_count,
        })
    }

    pub async fn query_catalog(&self, query: &CatalogQuery) -> AppResult<CatalogPage> {
        let rows = self.repo.list_media_item_catalog_rows().await?;
        let enabled_ids: HashSet<String> = self
            .drives
            .list_enabled_drives()
            .into_iter()
            .map(|d| d.drive_id)
            .collect();
        let mut counts = self.repo.get_persisted_anomaly_counts(&enabled_ids).await?;

        let attributed_orphans: u64 = counts.orphaned_by_item.values().copied().sum();
        if counts.orphaned_file_count > attributed_orphans && !enabled_ids.is_empty() {
            let item_by_key: HashMap<(MediaType, u32), &MediaItemRecord> = rows
                .iter()
                .map(|r| ((r.item.media_type, r.item.tmdb_id), &r.item))
                .collect();
            let orphaned_rows = self.repo.list_orphaned_drive_files().await?;
            for df in orphaned_rows {
                if !enabled_ids.contains(&df.drive_id) {
                    continue;
                }
                if df.media_item_id.is_some() {
                    continue;
                }
                if let Some(item_id) = self.attribute_orphan_item_id(&df, &item_by_key) {
                    *counts.orphaned_by_item.entry(item_id).or_default() += 1;
                }
            }
        }

        let mut categories_set = BTreeSet::new();
        let mut movie_count = 0u64;
        let mut tv_count = 0u64;
        let mut shadowed_item_count = 0u64;
        let mut orphaned_item_count = 0u64;

        let mut summaries = Vec::with_capacity(rows.len());
        for row in rows {
            match row.item.media_type {
                MediaType::Movie => movie_count += 1,
                MediaType::Tv => tv_count += 1,
            }
            if let Some(cat) = row.item.category.as_ref().filter(|s| !s.trim().is_empty()) {
                categories_set.insert(cat.clone());
            }
            let shadowed_count = counts
                .shadowed_by_item
                .get(&row.item.id)
                .copied()
                .unwrap_or(0);
            let orphaned_count = counts
                .orphaned_by_item
                .get(&row.item.id)
                .copied()
                .unwrap_or(0);
            if shadowed_count > 0 {
                shadowed_item_count += 1;
            }
            if orphaned_count > 0 {
                orphaned_item_count += 1;
            }
            let drives = row
                .drive_ids
                .iter()
                .map(|id| self.drive_badge(id))
                .collect();
            summaries.push(CatalogItemSummary {
                media_item_id: row.item.id,
                media_type: row.item.media_type,
                tmdb_id: row.item.tmdb_id,
                title: row.item.title,
                original_title: row.item.original_title,
                year: row.item.year,
                category: row.item.category,
                subcategory: row.item.subcategory,
                library_dir_rel_path: row.item.library_dir_rel_path,
                drives,
                library_file_count: row.library_file_count,
                season_count: row.season_count,
                episode_count: row.episode_count,
                total_size: row.total_size,
                resolutions: row.resolutions,
                video_codecs: row.video_codecs,
                hdr_formats: row.hdr_formats,
                shadowed_count,
                orphaned_count,
                updated_at: row.item.updated_at,
            });
        }

        let summary = CatalogSummaryCounts {
            total_items: u64::try_from(summaries.len()).unwrap_or(u64::MAX),
            movie_count,
            tv_count,
            shadowed_item_count,
            orphaned_item_count,
            shadowed_file_count: counts.shadowed_file_count,
            orphaned_file_count: counts.orphaned_file_count,
        };

        let keyword_lc = query
            .keyword
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase);
        let category_filter = query
            .category
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let drive_filter = query
            .drive_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let mut filtered: Vec<CatalogItemSummary> = summaries
            .into_iter()
            .filter(|item| {
                if let Some(mt) = query.media_type
                    && item.media_type != mt
                {
                    return false;
                }
                if let Some(cat) = category_filter
                    && item.category.as_deref() != Some(cat)
                {
                    return false;
                }
                if let Some(drive_id) = drive_filter
                    && !item.drives.iter().any(|d| d.drive_id == drive_id)
                {
                    return false;
                }
                match query.anomaly {
                    CatalogAnomalyFilter::All => {}
                    CatalogAnomalyFilter::Shadowed => {
                        if item.shadowed_count == 0 {
                            return false;
                        }
                    }
                    CatalogAnomalyFilter::Orphaned => {
                        if item.orphaned_count == 0 {
                            return false;
                        }
                    }
                    CatalogAnomalyFilter::Any => {
                        if item.shadowed_count == 0 && item.orphaned_count == 0 {
                            return false;
                        }
                    }
                }
                if let Some(kw) = &keyword_lc {
                    let tmdb_str = item.tmdb_id.to_string();
                    let matches = item.title.to_lowercase().contains(kw)
                        || item
                            .original_title
                            .as_deref()
                            .is_some_and(|orig| orig.to_lowercase().contains(kw))
                        || item.library_dir_rel_path.to_lowercase().contains(kw)
                        || item
                            .category
                            .as_deref()
                            .is_some_and(|c| c.to_lowercase().contains(kw))
                        || item
                            .subcategory
                            .as_deref()
                            .is_some_and(|s| s.to_lowercase().contains(kw))
                        || tmdb_str.contains(kw);
                    if !matches {
                        return false;
                    }
                }
                true
            })
            .collect();

        match query.sort {
            CatalogSort::UpdatedDesc => filtered.sort_by(|a, b| {
                b.updated_at
                    .cmp(&a.updated_at)
                    .then_with(|| b.media_item_id.cmp(&a.media_item_id))
            }),
            CatalogSort::TitleAsc => filtered.sort_by(|a, b| {
                a.title
                    .to_lowercase()
                    .cmp(&b.title.to_lowercase())
                    .then_with(|| a.media_item_id.cmp(&b.media_item_id))
            }),
            CatalogSort::YearDesc => filtered.sort_by(|a, b| {
                b.year
                    .as_deref()
                    .unwrap_or("")
                    .cmp(a.year.as_deref().unwrap_or(""))
                    .then_with(|| b.updated_at.cmp(&a.updated_at))
            }),
            CatalogSort::SizeDesc => filtered.sort_by(|a, b| {
                b.total_size
                    .cmp(&a.total_size)
                    .then_with(|| b.media_item_id.cmp(&a.media_item_id))
            }),
            CatalogSort::FilesDesc => filtered.sort_by(|a, b| {
                b.library_file_count
                    .cmp(&a.library_file_count)
                    .then_with(|| b.media_item_id.cmp(&a.media_item_id))
            }),
        }

        let total = u64::try_from(filtered.len()).unwrap_or(u64::MAX);
        let page_size = if query.page_size == 0 {
            DEFAULT_PAGE_SIZE
        } else {
            query.page_size.clamp(1, MAX_PAGE_SIZE)
        };
        let total_pages = if total == 0 {
            1
        } else {
            total.div_ceil(page_size)
        };
        let page = query.page.clamp(1, total_pages);
        let offset = usize::try_from((page - 1).saturating_mul(page_size)).unwrap_or(usize::MAX);
        let limit = usize::try_from(page_size).unwrap_or(MAX_PAGE_SIZE as usize);
        let items = filtered.into_iter().skip(offset).take(limit).collect();

        Ok(CatalogPage {
            items,
            total,
            page,
            page_size,
            total_pages,
            categories: categories_set.into_iter().collect(),
            summary,
        })
    }

    pub async fn get_item_detail(
        &self,
        media_item_id: i64,
        strm_base_url: &str,
    ) -> AppResult<Option<MediaItemDetailView>> {
        if media_item_id <= 0 {
            return Err(AppError::InvalidParameter(
                "media_item_id must be positive".to_owned(),
            ));
        }
        let Some(tree) = self.repo.get_media_item_tree_by_id(media_item_id).await? else {
            return Ok(None);
        };
        let shadowed_rows = self
            .repo
            .list_shadowed_drive_files_for_media_item(media_item_id)
            .await?;
        let orphaned_rows = self
            .repo
            .list_orphaned_drive_files_for_media_item(media_item_id)
            .await?;

        let enabled_ids: HashSet<String> = self
            .drives
            .list_enabled_drives()
            .into_iter()
            .map(|d| d.drive_id)
            .collect();
        let mut shadowed_by_winner: HashMap<i64, Vec<DriveFileRecord>> = HashMap::new();
        for df in shadowed_rows {
            if !enabled_ids.contains(&df.drive_id) {
                continue;
            }
            if let Some(winner_lf_id) = df.shadowed_by_library_file_id {
                shadowed_by_winner.entry(winner_lf_id).or_default().push(df);
            }
        }

        let mapper = SyncPathMapper::new("", &self.local_path);
        let local_root = self.local_path.trim_end_matches('/');

        let mut drive_ids = BTreeSet::new();
        let mut total_size = 0u64;

        let mut map_file = |rec: LibraryFileWithDriveRecord,
                            drive_ids: &mut BTreeSet<String>,
                            total_size: &mut u64| {
            drive_ids.insert(rec.drive_file.drive_id.clone());
            *total_size = total_size.saturating_add(rec.library_file.size);
            let badge = self.drive_badge(&rec.drive_file.drive_id);
            let local_full = match rec.library_file.file_role {
                LibraryFileRole::Video => mapper.logical_rel_to_local_strm_path(
                    &rec.library_file.logical_rel_path,
                    &rec.library_file.extension,
                ),
                LibraryFileRole::Subtitle => {
                    mapper.logical_rel_to_local_path(&rec.library_file.logical_rel_path)
                }
            };
            let strm_rel_path = local_full
                .strip_prefix(local_root)
                .map(|s| s.trim_start_matches('/').to_owned())
                .unwrap_or_else(|| rec.library_file.logical_rel_path.clone());
            let playback_url = match rec.library_file.file_role {
                LibraryFileRole::Video => Some(build_media_file_strm_url(
                    strm_base_url,
                    &rec.library_file.logical_rel_path,
                    rec.library_file.id,
                )),
                LibraryFileRole::Subtitle => None,
            };
            let shadowed_files = shadowed_by_winner
                .remove(&rec.library_file.id)
                .unwrap_or_default()
                .into_iter()
                .map(|df| self.build_shadowed_view(df, &rec))
                .collect();

            LibraryFileDetailView {
                library_file_id: rec.library_file.id,
                file_role: rec.library_file.file_role,
                subtitle_lang: rec.library_file.subtitle_lang,
                file_name: rec.library_file.file_name,
                logical_rel_path: rec.library_file.logical_rel_path,
                strm_rel_path,
                playback_url,
                extension: rec.library_file.extension,
                size: rec.library_file.size,
                resolution: rec.library_file.resolution,
                quality: rec.library_file.quality,
                video_codec: rec.library_file.video_codec,
                audio_codec: rec.library_file.audio_codec,
                hdr: rec.library_file.hdr,
                release_group: rec.library_file.release_group,
                drive_file_id: rec.drive_file.id,
                drive_id: rec.drive_file.drive_id,
                drive_name: badge.drive_name,
                provider: badge.provider,
                remote_file_id: rec.drive_file.remote_file_id,
                remote_path: rec.drive_file.remote_path,
                sync_state: rec.drive_file.sync_state,
                shadowed_files,
            }
        };

        let movie_files = tree
            .movie_files
            .into_iter()
            .map(|rec| map_file(rec, &mut drive_ids, &mut total_size))
            .collect();

        let mut seasons = Vec::with_capacity(tree.seasons.len());
        for s in tree.seasons {
            let mut episodes = Vec::with_capacity(s.episodes.len());
            for ep in s.episodes {
                let files = ep
                    .files
                    .into_iter()
                    .map(|rec| map_file(rec, &mut drive_ids, &mut total_size))
                    .collect();
                episodes.push(MediaEpisodeDetailView {
                    id: ep.episode.id,
                    season_number: ep.episode.season_number,
                    episode_number: ep.episode.episode_number,
                    second_episode_number: ep.episode.second_episode_number,
                    files,
                });
            }
            seasons.push(MediaSeasonDetailView {
                season: s.season,
                episodes,
            });
        }

        let drives = drive_ids
            .into_iter()
            .map(|id| self.drive_badge(&id))
            .collect();
        let item_by_id = HashMap::from([(tree.item.id, &tree.item)]);
        let item_by_key = HashMap::from([((tree.item.media_type, tree.item.tmdb_id), &tree.item)]);
        let orphaned_files: Vec<OrphanedDriveFileView> = orphaned_rows
            .into_iter()
            .filter_map(|df| {
                let view = self.build_orphaned_view(df, &item_by_id, &item_by_key);
                (view.media_item_id == Some(tree.item.id)).then_some(view)
            })
            .collect();

        Ok(Some(MediaItemDetailView {
            item: tree.item,
            drives,
            total_size,
            movie_files,
            seasons,
            orphaned_files,
        }))
    }

    pub async fn list_anomalies(&self) -> AppResult<LibraryAnomaliesView> {
        let enabled_ids: HashSet<String> = self
            .drives
            .list_enabled_drives()
            .into_iter()
            .map(|d| d.drive_id)
            .collect();
        let shadowed_rows = self.repo.list_shadowed_drive_files().await?;
        let orphaned_rows = self.repo.list_orphaned_drive_files().await?;

        let mut shadowed_files: Vec<ShadowedDriveFileView> = shadowed_rows
            .into_iter()
            .filter(|row| enabled_ids.contains(&row.drive_file.drive_id))
            .map(|ShadowedDriveFileWithWinner { drive_file, winner }| {
                self.build_shadowed_view(drive_file, &winner)
            })
            .collect();
        shadowed_files.sort_by(|a, b| {
            a.media_item_id
                .cmp(&b.media_item_id)
                .then(a.drive_file_id.cmp(&b.drive_file_id))
        });

        let has_unattributed_orphan = orphaned_rows.iter().any(|df| df.media_item_id.is_none());
        let hydrated_items: Vec<MediaItemRecord> = if has_unattributed_orphan {
            self.repo
                .list_media_items()
                .await?
                .into_iter()
                .map(|s| s.item)
                .collect()
        } else {
            let ids: Vec<i64> = orphaned_rows
                .iter()
                .filter_map(|df| df.media_item_id)
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            self.repo.find_media_items_by_ids(&ids).await?
        };
        let item_by_id: HashMap<i64, &MediaItemRecord> =
            hydrated_items.iter().map(|i| (i.id, i)).collect();
        let item_by_key: HashMap<(MediaType, u32), &MediaItemRecord> = hydrated_items
            .iter()
            .map(|i| ((i.media_type, i.tmdb_id), i))
            .collect();

        let mut orphaned_files: Vec<OrphanedDriveFileView> = orphaned_rows
            .into_iter()
            .map(|df| self.build_orphaned_view(df, &item_by_id, &item_by_key))
            .collect();
        orphaned_files.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then(a.drive_file_id.cmp(&b.drive_file_id))
        });
        Ok(LibraryAnomaliesView {
            shadowed_files,
            orphaned_files,
        })
    }

    pub async fn probe_library_file(
        &self,
        library_file_id: i64,
        user_agent: Option<&str>,
    ) -> AppResult<PlaybackProbeResult> {
        if library_file_id <= 0 {
            return Err(AppError::InvalidParameter(
                "library_file_id must be positive".to_owned(),
            ));
        }
        let resolver = self.resolver.as_ref().ok_or_else(|| {
            AppError::Internal("playback probe resolver is not configured".to_owned())
        })?;
        let record = self
            .repo
            .get_library_file_with_drive_file(library_file_id)
            .await?
            .ok_or_else(|| {
                AppError::NotFound(format!("library file {library_file_id} not found"))
            })?;
        if record.library_file.file_role != LibraryFileRole::Video {
            return Err(AppError::InvalidParameter(
                "only video library files support 302 playback probe".to_owned(),
            ));
        }

        let effective_ua = user_agent
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_PROBE_USER_AGENT);
        let drive_id = record.drive_file.drive_id.clone();
        let drive_name = self.drive_name(&drive_id);

        let started = Instant::now();
        let res = resolver
            .resolve_target(
                &StrmTarget::MediaFile { library_file_id },
                Some(effective_ua),
            )
            .await;
        let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);

        match res {
            Ok(url) => Ok(PlaybackProbeResult {
                library_file_id,
                ok: true,
                latency_ms,
                drive_id,
                drive_name,
                redacted_url: Some(redact_cdn_url(&url)),
                error: None,
            }),
            Err(err) => Ok(PlaybackProbeResult {
                library_file_id,
                ok: false,
                latency_ms,
                drive_id,
                drive_name,
                redacted_url: None,
                error: Some(err),
            }),
        }
    }

    fn drive_name(&self, drive_id: &str) -> String {
        self.drives
            .get_drive(drive_id)
            .map(|d| d.name)
            .unwrap_or_else(|| drive_id.to_owned())
    }

    fn drive_badge(&self, drive_id: &str) -> MediaDriveBadge {
        match self.drives.get_drive(drive_id) {
            Some(registered) => MediaDriveBadge {
                drive_id: registered.drive_id,
                drive_name: registered.name,
                provider: Some(registered.provider),
            },
            None => MediaDriveBadge {
                drive_id: drive_id.to_owned(),
                drive_name: drive_id.to_owned(),
                provider: None,
            },
        }
    }

    fn build_shadowed_view(
        &self,
        df: DriveFileRecord,
        winner: &LibraryFileWithDriveRecord,
    ) -> ShadowedDriveFileView {
        let badge = self.drive_badge(&df.drive_id);
        let winner_drive_name = self.drive_name(&winner.drive_file.drive_id);
        ShadowedDriveFileView {
            drive_file_id: df.id,
            drive_id: df.drive_id,
            drive_name: badge.drive_name,
            provider: badge.provider,
            remote_file_id: df.remote_file_id,
            remote_path: df.remote_path,
            file_name: df.file_name,
            size: df.size,
            updated_at: df.updated_at,
            winner_library_file_id: winner.library_file.id,
            winner_drive_id: winner.drive_file.drive_id.clone(),
            winner_drive_name,
            winner_remote_path: winner.drive_file.remote_path.clone(),
            winner_size: winner.drive_file.size,
            media_item_id: winner.media_item.id,
            media_type: winner.media_item.media_type,
            tmdb_id: winner.media_item.tmdb_id,
            media_title: winner.media_item.title.clone(),
            season_number: winner.season_number,
            episode_number: winner.episode_number,
            file_role: winner.library_file.file_role,
        }
    }

    fn attribute_orphan_item_id(
        &self,
        df: &DriveFileRecord,
        item_by_key: &HashMap<(MediaType, u32), &MediaItemRecord>,
    ) -> Option<i64> {
        let drive = self.drives.get_drive(&df.drive_id)?;
        if let Some(parsed) =
            parse_library_drive_file(&drive.remote_path, &df.remote_path, &df.file_name)
            && let Some(item) =
                item_by_key.get(&(parsed.media_item.media_type, parsed.media_item.tmdb_id))
        {
            return Some(item.id);
        }
        let rel = relative_remote_path(&drive.remote_path, &df.remote_path)?;
        item_by_key.values().copied().find_map(|item| {
            let prefix = item.library_dir_rel_path.trim_end_matches('/');
            (!prefix.is_empty() && (rel == prefix || rel.starts_with(&format!("{prefix}/"))))
                .then_some(item.id)
        })
    }

    fn build_orphaned_view(
        &self,
        df: DriveFileRecord,
        item_by_id: &HashMap<i64, &MediaItemRecord>,
        item_by_key: &HashMap<(MediaType, u32), &MediaItemRecord>,
    ) -> OrphanedDriveFileView {
        let badge = self.drive_badge(&df.drive_id);
        let drive = self.drives.get_drive(&df.drive_id);
        let parsed = drive
            .as_ref()
            .and_then(|d| parse_library_drive_file(&d.remote_path, &df.remote_path, &df.file_name));
        let persisted_item = df.media_item_id.and_then(|id| item_by_id.get(&id).copied());
        let (
            mut media_item_id,
            mut media_type,
            mut tmdb_id,
            mut media_title,
            season_number,
            episode_number,
        ) = match (persisted_item, parsed) {
            (Some(item), Some(ref p)) => (
                Some(item.id),
                Some(item.media_type),
                Some(item.tmdb_id),
                Some(item.title.clone()),
                p.episode.as_ref().map(|e| e.season_number),
                p.episode.as_ref().map(|e| e.episode_number),
            ),
            (Some(item), None) => (
                Some(item.id),
                Some(item.media_type),
                Some(item.tmdb_id),
                Some(item.title.clone()),
                None,
                None,
            ),
            (None, Some(ref p)) => {
                let matched_item =
                    item_by_key.get(&(p.media_item.media_type, p.media_item.tmdb_id));
                (
                    matched_item.map(|item| item.id),
                    Some(p.media_item.media_type),
                    Some(p.media_item.tmdb_id),
                    matched_item
                        .map(|item| item.title.clone())
                        .or_else(|| Some(p.media_item.title.clone())),
                    p.episode.as_ref().map(|e| e.season_number),
                    p.episode.as_ref().map(|e| e.episode_number),
                )
            }
            (None, None) => (None, None, None, None, None, None),
        };
        if media_item_id.is_none()
            && let Some(rel) = drive
                .as_ref()
                .and_then(|d| relative_remote_path(&d.remote_path, &df.remote_path))
            && let Some(item) = item_by_key.values().copied().find(|item| {
                let prefix = item.library_dir_rel_path.trim_end_matches('/');
                !prefix.is_empty() && (rel == prefix || rel.starts_with(&format!("{prefix}/")))
            })
        {
            media_item_id = Some(item.id);
            media_type = Some(item.media_type);
            tmdb_id = Some(item.tmdb_id);
            media_title = Some(item.title.clone());
        }
        OrphanedDriveFileView {
            drive_file_id: df.id,
            drive_id: df.drive_id,
            drive_name: badge.drive_name,
            provider: badge.provider,
            remote_file_id: df.remote_file_id,
            remote_path: df.remote_path,
            file_name: df.file_name,
            size: df.size,
            orphaned_reason: df.orphaned_reason,
            updated_at: df.updated_at,
            media_item_id,
            media_type,
            tmdb_id,
            media_title,
            season_number,
            episode_number,
        }
    }
}

pub fn redact_cdn_url(raw: &str) -> String {
    let Ok(mut parsed) = Url::parse(raw) else {
        return match raw.split_once('?') {
            Some((prefix, _)) => format!("{prefix}?***"),
            None => raw.to_owned(),
        };
    };

    if parsed.password().is_some() {
        let _ = parsed.set_password(Some("***"));
    }
    let query_keys: Vec<String> = parsed.query_pairs().map(|(k, _)| k.into_owned()).collect();
    if !query_keys.is_empty() {
        let mut pairs = parsed.query_pairs_mut();
        pairs.clear();
        for key in query_keys {
            pairs.append_pair(&key, "***");
        }
    }
    parsed.into()
}

#[cfg(test)]
#[path = "media_library_tests.rs"]
mod tests;
