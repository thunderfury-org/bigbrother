use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use chrono::Utc;
use tracing::{debug, info, warn};

use crate::{
    domain::{
        drive::DriveProviderKind,
        library::{
            LibraryFileRole, StrmTarget, build_media_file_strm_url,
            media_path::{
                LibrarySlotKey, ParsedLibraryDriveFile, parse_library_drive_file,
                relative_remote_path,
            },
            parse_strm_target,
            path_mapping::{SyncPathMapper, normalize_remote_path},
            sync_plan::{LocalNode, PlannedFile, PlannedFileKind, SyncPlan, build_sync_plan},
        },
        media::MediaType,
        share::FileHash,
    },
    error::{AppError, AppResult},
};

use super::{
    library_locks::LibraryLockCoordinator,
    ports::{
        CommitLibraryFileInput, DriveFileRecord, DriveFileSyncState, DriveFileUpsert,
        DriveRegistryHandle, DriveSyncStateUpsert, EpisodeSlotInput, FileStoreHandle,
        LibraryFileMetadataInput, LibraryFileWithDriveRecord, LibraryGatewayHandle,
        LibraryMediaUpdate, LibraryMediaUpdateKind, LibraryUpdateNotifierHandle, MediaItemUpsert,
        MediaLibraryRepo, OrphanMediaItemLink, PersistedDriveSyncStatus, RegisteredDrive,
        ShadowedDriveFileLink, notify_library_updates,
    },
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum SyncTarget {
    #[default]
    AllEnabled,
    Drive(String),
}

#[derive(Debug, Clone)]
pub struct SyncStrmConfig {
    pub local_path: String,
    pub strm_download_url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveSyncStatus {
    Succeeded,
    Failed,
}

impl DriveSyncStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveSyncOutcome {
    pub drive_id: String,
    pub drive_name: String,
    pub priority: i32,
    pub status: DriveSyncStatus,
    pub scanned_files: u64,
    pub scanned_dirs: u64,
    pub upserted_files: u64,
    pub pruned_files: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaConflictCandidate {
    pub drive_id: String,
    pub drive_name: String,
    pub drive_priority: i32,
    pub remote_path: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaSyncConflict {
    pub media_type: MediaType,
    pub tmdb_id: u32,
    pub season_number: Option<u32>,
    pub episode_number: Option<u32>,
    pub file_role: LibraryFileRole,
    pub winner_drive_id: String,
    pub winner_logical_rel_path: String,
    pub winner_size: u64,
    pub candidates: Vec<MediaConflictCandidate>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub created: u32,
    pub modified: u32,
    pub deleted: u32,
    pub unchanged: u32,
    pub skipped_unmatched: u32,
    pub conflict_count: u32,
    pub conflicts: Vec<MediaSyncConflict>,
    pub drives: Vec<DriveSyncOutcome>,
}

impl SyncReport {
    fn record_change(&mut self, kind: Option<LibraryMediaUpdateKind>) {
        match kind {
            Some(LibraryMediaUpdateKind::Created) => self.created += 1,
            Some(LibraryMediaUpdateKind::Modified) => self.modified += 1,
            Some(LibraryMediaUpdateKind::Deleted) => self.deleted += 1,
            None => self.unchanged += 1,
        }
    }
}

#[derive(Clone)]
pub struct SyncStrmService {
    drive_registry: DriveRegistryHandle,
    media_library: MediaLibraryRepo,
    locks: LibraryLockCoordinator,
    file_store: FileStoreHandle,
    notifier: LibraryUpdateNotifierHandle,
    config: SyncStrmConfig,
}

impl SyncStrmService {
    pub fn new(
        drive_registry: DriveRegistryHandle,
        media_library: MediaLibraryRepo,
        locks: LibraryLockCoordinator,
        file_store: FileStoreHandle,
        notifier: LibraryUpdateNotifierHandle,
        config: SyncStrmConfig,
    ) -> Self {
        Self {
            drive_registry,
            media_library,
            locks,
            file_store,
            notifier,
            config,
        }
    }

    pub fn build_media_file_strm_url(
        &self,
        logical_rel_path: &str,
        library_file_id: i64,
    ) -> String {
        build_media_file_strm_url(
            &self.config.strm_download_url,
            logical_rel_path,
            library_file_id,
        )
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn execute(&self) -> AppResult<SyncReport> {
        self.execute_target(SyncTarget::AllEnabled).await
    }

    pub async fn execute_target(&self, target: SyncTarget) -> AppResult<SyncReport> {
        let enabled_drives = self.drive_registry.list_enabled_drives();
        let target_drives = self.resolve_target_drives(&enabled_drives, &target)?;

        let started_at = Utc::now();
        let sync_generation = started_at.timestamp_micros().max(1);
        let mut report = SyncReport::default();
        let mut reconciled_drives = HashSet::new();
        let mut failed_drives = HashSet::new();
        let mut first_error: Option<AppError> = None;

        for drive in &target_drives {
            let outcome = self
                .scan_and_reconcile_single_drive(drive, sync_generation)
                .await;
            match outcome {
                Ok(success) => {
                    reconciled_drives.insert(drive.drive_id.clone());
                    report.drives.push(success);
                }
                Err(err) => {
                    warn!(
                        drive_id = %drive.drive_id,
                        drive_name = %drive.name,
                        error = %err,
                        "Drive inventory scan failed during library sync"
                    );
                    failed_drives.insert(drive.drive_id.clone());
                    report.drives.push(DriveSyncOutcome {
                        drive_id: drive.drive_id.clone(),
                        drive_name: drive.name.clone(),
                        priority: drive.priority,
                        status: DriveSyncStatus::Failed,
                        scanned_files: 0,
                        scanned_dirs: 0,
                        upserted_files: 0,
                        pruned_files: 0,
                        error: Some(err.to_string()),
                    });
                    if first_error.is_none() {
                        first_error = Some(err);
                    }
                }
            }
        }

        if reconciled_drives.is_empty()
            && let Some(err) = first_error
        {
            self.persist_drive_sync_outcomes(&report, started_at, Utc::now(), None)
                .await;
            return Err(err);
        }

        let post_scan_res: AppResult<()> = async {
            let (conflicts, skipped_unmatched) = self
                .reconcile_unified_media_library(&enabled_drives, &failed_drives)
                .await?;
            report.skipped_unmatched = skipped_unmatched;
            report.conflict_count = u32::try_from(conflicts.len()).unwrap_or(u32::MAX);
            report.conflicts = conflicts;

            self.media_library.prune_empty_media_nodes().await?;

            let drive_gateways: HashMap<String, LibraryGatewayHandle> = enabled_drives
                .iter()
                .map(|d| (d.drive_id.clone(), d.gateway.clone()))
                .collect();
            let plan = self.build_local_sync_plan(&drive_gateways).await?;
            self.execute_plan(plan, &drive_gateways, &mut report)
                .await?;
            Ok(())
        }
        .await;

        let finished_at = Utc::now();
        match post_scan_res {
            Ok(()) => {
                self.persist_drive_sync_outcomes(&report, started_at, finished_at, None)
                    .await;
                Ok(report)
            }
            Err(err) => {
                let err_msg = err.to_string();
                self.persist_drive_sync_outcomes(&report, started_at, finished_at, Some(&err_msg))
                    .await;
                Err(err)
            }
        }
    }

    async fn persist_drive_sync_outcomes(
        &self,
        report: &SyncReport,
        started_at: chrono::DateTime<Utc>,
        finished_at: chrono::DateTime<Utc>,
        global_error: Option<&str>,
    ) {
        if report.drives.is_empty() {
            return;
        }
        let upserts: Vec<DriveSyncStateUpsert> = report
            .drives
            .iter()
            .map(|outcome| {
                let (
                    status,
                    error,
                    strm_created,
                    strm_modified,
                    strm_deleted,
                    strm_unchanged,
                    skipped,
                ) = match (outcome.status, global_error) {
                    (DriveSyncStatus::Failed, _) => (
                        PersistedDriveSyncStatus::Failed,
                        outcome.error.clone(),
                        0,
                        0,
                        0,
                        0,
                        0,
                    ),
                    (DriveSyncStatus::Succeeded, Some(err)) => (
                        PersistedDriveSyncStatus::Failed,
                        Some(err.to_owned()),
                        report.created,
                        report.modified,
                        report.deleted,
                        report.unchanged,
                        report.skipped_unmatched,
                    ),
                    (DriveSyncStatus::Succeeded, None) => (
                        PersistedDriveSyncStatus::Succeeded,
                        None,
                        report.created,
                        report.modified,
                        report.deleted,
                        report.unchanged,
                        report.skipped_unmatched,
                    ),
                };
                DriveSyncStateUpsert {
                    drive_id: outcome.drive_id.clone(),
                    status,
                    started_at,
                    finished_at,
                    error,
                    scanned_files: outcome.scanned_files,
                    scanned_dirs: outcome.scanned_dirs,
                    upserted_files: outcome.upserted_files,
                    pruned_files: outcome.pruned_files,
                    strm_created,
                    strm_modified,
                    strm_deleted,
                    strm_unchanged,
                    skipped_unmatched: skipped,
                }
            })
            .collect();
        if let Err(err) = self.media_library.upsert_drive_sync_states(&upserts).await {
            warn!(error = %err, "Failed to persist per-drive sync state");
        }
    }

    fn resolve_target_drives(
        &self,
        enabled_drives: &[RegisteredDrive],
        target: &SyncTarget,
    ) -> AppResult<Vec<RegisteredDrive>> {
        match target {
            SyncTarget::AllEnabled => {
                if enabled_drives.is_empty() {
                    return Err(AppError::InvalidParameter(
                        "no enabled drives configured".to_owned(),
                    ));
                }
                Ok(enabled_drives.to_vec())
            }
            SyncTarget::Drive(raw_id) => {
                let drive_id = raw_id.trim();
                if drive_id.is_empty() {
                    return Err(AppError::InvalidParameter(
                        "drive_id must not be empty".to_owned(),
                    ));
                }
                if let Some(drive) = enabled_drives.iter().find(|d| d.drive_id == drive_id) {
                    return Ok(vec![drive.clone()]);
                }
                match self.drive_registry.get_drive(drive_id) {
                    Some(_) => Err(AppError::InvalidParameter(format!(
                        "drive '{drive_id}' is disabled"
                    ))),
                    None => Err(AppError::NotFound(format!("drive '{drive_id}' not found"))),
                }
            }
        }
    }

    async fn scan_and_reconcile_single_drive(
        &self,
        drive: &RegisteredDrive,
        sync_generation: i64,
    ) -> AppResult<DriveSyncOutcome> {
        let _drive_guard = self.locks.acquire_drive_exclusive(&drive.drive_id).await?;
        let normalized_root = normalize_remote_path(&drive.remote_path);
        let root_id = drive
            .gateway
            .get_library_dir_id_by_path(&normalized_root)
            .await?
            .ok_or_else(|| {
                AppError::NotFound(format!("remote path not found: {}", drive.remote_path))
            })?;

        let (entries, scanned_files, scanned_dirs) = self
            .collect_remote_drive_entries(drive, &normalized_root, root_id)
            .await?;

        let reconcile = self
            .media_library
            .reconcile_drive_inventory(&drive.drive_id, &entries, sync_generation)
            .await?;

        Ok(DriveSyncOutcome {
            drive_id: drive.drive_id.clone(),
            drive_name: drive.name.clone(),
            priority: drive.priority,
            status: DriveSyncStatus::Succeeded,
            scanned_files,
            scanned_dirs,
            upserted_files: reconcile.upserted_count,
            pruned_files: u64::try_from(reconcile.pruned_drive_file_ids.len()).unwrap_or(u64::MAX),
            error: None,
        })
    }

    async fn collect_remote_drive_entries(
        &self,
        drive: &RegisteredDrive,
        normalized_root: &str,
        root_dir_id: String,
    ) -> AppResult<(Vec<DriveFileUpsert>, u64, u64)> {
        let mut entries = Vec::new();
        let mut seen_remote_ids = HashSet::new();
        let mut scanned_files = 0u64;
        let mut scanned_dirs = 0u64;

        let root_name = normalized_root
            .rsplit('/')
            .find(|s| !s.is_empty())
            .unwrap_or("/")
            .to_owned();
        if seen_remote_ids.insert(root_dir_id.clone()) {
            scanned_dirs += 1;
            entries.push(DriveFileUpsert {
                drive_id: drive.drive_id.clone(),
                remote_file_id: root_dir_id.clone(),
                parent_remote_file_id: None,
                file_name: root_name,
                remote_path: normalized_root.to_owned(),
                is_dir: true,
                size: 0,
                hash: None,
                provider_meta_json: None,
            });
        }

        let mut stack = vec![(normalized_root.to_owned(), root_dir_id)];
        while let Some((current_path, current_dir_id)) = stack.pop() {
            let files = drive
                .gateway
                .list_library_files(current_dir_id.as_str())
                .await?;
            let path_prefix = if current_path == "/" {
                String::new()
            } else {
                current_path.clone()
            };
            for file in files {
                let child_path = format!("{path_prefix}/{}", file.file_name);
                let normalized_child_path = normalize_remote_path(&child_path);
                if !seen_remote_ids.insert(file.file_id.clone()) {
                    continue;
                }
                if file.is_dir {
                    scanned_dirs += 1;
                    stack.push((normalized_child_path.clone(), file.file_id.clone()));
                } else {
                    scanned_files += 1;
                }
                let hash = if file.is_dir {
                    None
                } else {
                    parse_drive_file_hash(drive.provider, &file.hash)
                };
                entries.push(DriveFileUpsert {
                    drive_id: drive.drive_id.clone(),
                    remote_file_id: file.file_id,
                    parent_remote_file_id: Some(current_dir_id.clone()),
                    file_name: file.file_name,
                    remote_path: normalized_child_path,
                    is_dir: file.is_dir,
                    size: file.size,
                    hash,
                    provider_meta_json: file.provider_meta_json,
                });
            }
        }

        Ok((entries, scanned_files, scanned_dirs))
    }

    async fn reconcile_unified_media_library(
        &self,
        enabled_drives: &[RegisteredDrive],
        failed_drives: &HashSet<String>,
    ) -> AppResult<(Vec<MediaSyncConflict>, u32)> {
        let drive_meta: HashMap<String, (usize, &RegisteredDrive)> = enabled_drives
            .iter()
            .enumerate()
            .map(|(rank, drive)| (drive.drive_id.clone(), (rank, drive)))
            .collect();

        let existing_all = self.media_library.list_all_library_files().await?;
        let mut existing_slot_active_df: HashMap<LibrarySlotKey, i64> = HashMap::new();
        for lf in &existing_all {
            if let Some(slot_key) = slot_key_from_existing_record(lf) {
                existing_slot_active_df.insert(slot_key, lf.library_file.active_drive_file_id);
            }
        }

        // Gather all active non-dir candidates from enabled drives in DB.
        let mut grouped_candidates: BTreeMap<
            (MediaType, u32),
            BTreeMap<LibrarySlotKey, Vec<CandidateEntry>>,
        > = BTreeMap::new();
        let mut skipped_unmatched = 0u32;
        let mut seen_df_ids = HashSet::new();

        for (config_order, drive) in enabled_drives.iter().enumerate() {
            let files = self
                .media_library
                .list_drive_files_by_drive(&drive.drive_id)
                .await?;
            for df in files {
                if df.is_dir || df.sync_state != DriveFileSyncState::Active {
                    continue;
                }
                seen_df_ids.insert(df.id);
                if let Some(parsed) =
                    parse_library_drive_file(&drive.remote_path, &df.remote_path, &df.file_name)
                {
                    let group_key = (parsed.media_item.media_type, parsed.media_item.tmdb_id);
                    let is_bound = existing_slot_active_df
                        .get(&parsed.slot_key)
                        .is_some_and(|bound_id| *bound_id == df.id);
                    grouped_candidates
                        .entry(group_key)
                        .or_default()
                        .entry(parsed.slot_key.clone())
                        .or_default()
                        .push(CandidateEntry {
                            drive_file: df,
                            parsed,
                            drive_name: drive.name.clone(),
                            drive_priority: drive.priority,
                            config_order,
                            is_currently_bound: is_bound,
                        });
                } else {
                    skipped_unmatched += 1;
                    debug!(
                        drive_id = %drive.drive_id,
                        remote_path = %df.remote_path,
                        "Skipped unmatched drive_file during library sync"
                    );
                }
            }
        }

        // Preserve existing library_files belonging to drives that failed during this sync run
        // unless superseded by a better candidate on an active drive.
        for lf in &existing_all {
            if failed_drives.contains(&lf.drive_file.drive_id)
                && let Some((config_order, drive)) = drive_meta.get(&lf.drive_file.drive_id)
                && !seen_df_ids.contains(&lf.drive_file.id)
                && let Some(parsed) = parse_library_drive_file(
                    &drive.remote_path,
                    &lf.drive_file.remote_path,
                    &lf.drive_file.file_name,
                )
            {
                let group_key = (parsed.media_item.media_type, parsed.media_item.tmdb_id);
                grouped_candidates
                    .entry(group_key)
                    .or_default()
                    .entry(parsed.slot_key.clone())
                    .or_default()
                    .push(CandidateEntry {
                        drive_file: lf.drive_file.clone(),
                        parsed,
                        drive_name: drive.name.clone(),
                        drive_priority: drive.priority,
                        config_order: *config_order,
                        is_currently_bound: true,
                    });
            }
        }

        // Resolve initial winners so Pass 1 can detect cross-slot moves/renames cleanly.
        let mut claimed_drive_file_to_slot: HashMap<i64, LibrarySlotKey> = HashMap::new();
        let mut claimed_logical_path_to_slot: HashMap<String, LibrarySlotKey> = HashMap::new();
        for slots in grouped_candidates.values_mut() {
            for (slot_key, candidates) in slots.iter_mut() {
                candidates.sort_by(compare_candidates);
                if let Some(winner) = candidates.first() {
                    claimed_drive_file_to_slot.insert(winner.drive_file.id, slot_key.clone());
                    claimed_logical_path_to_slot
                        .insert(winner.parsed.logical_rel_path.clone(), slot_key.clone());
                }
            }
        }

        let mut all_groups: BTreeSet<(MediaType, u32)> =
            grouped_candidates.keys().copied().collect();
        for lf in &existing_all {
            all_groups.insert((lf.media_item.media_type, lf.media_item.tmdb_id));
        }

        // Pass 1: Delete obsolete or displaced library_file rows under per-media lock.
        for &(media_type, tmdb_id) in &all_groups {
            let _media_guard = self.locks.acquire_media(media_type, tmdb_id).await?;
            let existing = self
                .media_library
                .find_media_library_files(media_type, tmdb_id, None, None)
                .await?;
            let desired_slots = grouped_candidates.get(&(media_type, tmdb_id));

            for lf in existing {
                if is_protected_existing_lf(&lf, &drive_meta, failed_drives) {
                    continue;
                }
                let Some(lf_slot) = slot_key_from_existing_record(&lf) else {
                    self.delete_library_file_and_cleanup_missing(lf.library_file.id)
                        .await?;
                    continue;
                };
                let has_winner = desired_slots.is_some_and(|slots| slots.contains_key(&lf_slot));
                let displaced_by_df = claimed_drive_file_to_slot
                    .get(&lf.library_file.active_drive_file_id)
                    .is_some_and(|claimer| *claimer != lf_slot);
                let displaced_by_path = claimed_logical_path_to_slot
                    .get(&lf.library_file.logical_rel_path)
                    .is_some_and(|claimer| *claimer != lf_slot);

                if !has_winner || displaced_by_df || displaced_by_path {
                    self.delete_library_file_and_cleanup_missing(lf.library_file.id)
                        .await?;
                }
            }
        }

        // Pass 2: Commit winners per media group under per-media lock, re-checking live DB
        // state to protect any concurrent imports that committed after DriveExclusiveGuard dropped.
        let mut conflicts = Vec::new();
        let mut shadowed_links: Vec<ShadowedDriveFileLink> = Vec::new();
        let mut item_by_key: HashMap<(MediaType, u32), (i64, String)> = HashMap::new();
        for (&(media_type, tmdb_id), slots) in &grouped_candidates {
            let _media_guard = self.locks.acquire_media(media_type, tmdb_id).await?;
            let live_existing = self
                .media_library
                .find_media_library_files(media_type, tmdb_id, None, None)
                .await?;
            let mut live_by_slot: HashMap<LibrarySlotKey, LibraryFileWithDriveRecord> =
                HashMap::new();
            for lf in live_existing {
                if let Some(slot_key) = slot_key_from_existing_record(&lf) {
                    live_by_slot.insert(slot_key, lf);
                }
            }

            for (slot_key, base_candidates) in slots {
                let mut candidates = base_candidates.clone();
                if let Some(live_lf) = live_by_slot.get(slot_key) {
                    // Refresh `is_currently_bound` against live DB state.
                    for cand in &mut candidates {
                        cand.is_currently_bound =
                            cand.drive_file.id == live_lf.library_file.active_drive_file_id;
                    }
                    // Preserve any concurrent import on an enabled non-failed drive that arrived
                    // after drive inventory scan (sync_generation is None).
                    if live_lf.drive_file.sync_state == DriveFileSyncState::Active
                        && live_lf.drive_file.sync_generation.is_none()
                        && !failed_drives.contains(&live_lf.drive_file.drive_id)
                        && !candidates
                            .iter()
                            .any(|c| c.drive_file.id == live_lf.drive_file.id)
                        && let Some((config_order, drive)) =
                            drive_meta.get(&live_lf.drive_file.drive_id)
                        && let Some(parsed) = parse_library_drive_file(
                            &drive.remote_path,
                            &live_lf.drive_file.remote_path,
                            &live_lf.drive_file.file_name,
                        )
                    {
                        candidates.push(CandidateEntry {
                            drive_file: live_lf.drive_file.clone(),
                            parsed,
                            drive_name: drive.name.clone(),
                            drive_priority: drive.priority,
                            config_order: *config_order,
                            is_currently_bound: true,
                        });
                    }
                }

                candidates.sort_by(compare_candidates);
                let Some(winner) = candidates.first() else {
                    continue;
                };

                if candidates.len() > 1 {
                    let conflict = MediaSyncConflict {
                        media_type,
                        tmdb_id,
                        season_number: winner.parsed.episode.as_ref().map(|e| e.season_number),
                        episode_number: winner.parsed.episode.as_ref().map(|e| e.episode_number),
                        file_role: winner.parsed.file_role,
                        winner_drive_id: winner.drive_file.drive_id.clone(),
                        winner_logical_rel_path: winner.parsed.logical_rel_path.clone(),
                        winner_size: winner.drive_file.size,
                        candidates: candidates
                            .iter()
                            .map(|c| MediaConflictCandidate {
                                drive_id: c.drive_file.drive_id.clone(),
                                drive_name: c.drive_name.clone(),
                                drive_priority: c.drive_priority,
                                remote_path: c.drive_file.remote_path.clone(),
                                size: c.drive_file.size,
                            })
                            .collect(),
                    };
                    warn!(
                        media_type = %conflict.media_type,
                        tmdb_id = conflict.tmdb_id,
                        winner_drive = %conflict.winner_drive_id,
                        winner_path = %conflict.winner_logical_rel_path,
                        candidate_count = conflict.candidates.len(),
                        "Resolved multi-drive media conflict deterministically"
                    );
                    conflicts.push(conflict);
                }

                let (winner_lf_id, winner_item_id, winner_dir_rel_path) = if let Some(live) =
                    live_by_slot
                        .get(slot_key)
                        .filter(|live| library_file_matches_winner(live, winner))
                {
                    (
                        live.library_file.id,
                        live.media_item.id,
                        live.media_item.library_dir_rel_path.clone(),
                    )
                } else {
                    let input = build_commit_input(winner);
                    let res = self
                        .media_library
                        .commit_library_file_binding(&input)
                        .await?;
                    if let Some(old_df) = res.replaced_drive_file
                        && old_df.sync_state == DriveFileSyncState::Missing
                        && !old_df.is_orphaned
                    {
                        self.media_library
                            .delete_drive_file_by_id(old_df.id)
                            .await?;
                    }
                    (
                        res.record.library_file.id,
                        res.record.media_item.id,
                        res.record.media_item.library_dir_rel_path,
                    )
                };

                item_by_key
                    .entry((media_type, tmdb_id))
                    .or_insert((winner_item_id, winner_dir_rel_path));
                for loser in candidates.iter().skip(1) {
                    if !loser.drive_file.is_orphaned {
                        shadowed_links.push(ShadowedDriveFileLink {
                            drive_file_id: loser.drive_file.id,
                            shadowed_by_library_file_id: winner_lf_id,
                            media_item_id: winner_item_id,
                        });
                    }
                }
            }
        }

        // Persist shadowed winner links and orphan media_item attribution so read paths
        // never need to scan drive_file / library_file to recompute conflicts.
        let orphaned_rows = self.media_library.list_orphaned_drive_files().await?;
        let mut orphan_links = Vec::new();
        if !orphaned_rows.is_empty() {
            for lf in &existing_all {
                if failed_drives.contains(&lf.drive_file.drive_id) {
                    item_by_key
                        .entry((lf.media_item.media_type, lf.media_item.tmdb_id))
                        .or_insert_with(|| {
                            (lf.media_item.id, lf.media_item.library_dir_rel_path.clone())
                        });
                }
            }
            for df in orphaned_rows {
                let drive = self.drive_registry.get_drive(&df.drive_id);
                let mut attributed_item_id = drive
                    .as_ref()
                    .and_then(|d| {
                        parse_library_drive_file(&d.remote_path, &df.remote_path, &df.file_name)
                    })
                    .and_then(|p| {
                        item_by_key
                            .get(&(p.media_item.media_type, p.media_item.tmdb_id))
                            .map(|(id, _)| *id)
                    });
                if attributed_item_id.is_none()
                    && let Some(rel) = drive
                        .as_ref()
                        .and_then(|d| relative_remote_path(&d.remote_path, &df.remote_path))
                {
                    attributed_item_id = item_by_key.values().find_map(|(id, dir_rel)| {
                        let prefix = dir_rel.trim_end_matches('/');
                        (!prefix.is_empty()
                            && (rel == prefix || rel.starts_with(&format!("{prefix}/"))))
                        .then_some(*id)
                    });
                }
                if attributed_item_id != df.media_item_id {
                    orphan_links.push(OrphanMediaItemLink {
                        drive_file_id: df.id,
                        media_item_id: attributed_item_id,
                    });
                }
            }
        }
        self.media_library
            .sync_drive_file_anomaly_links(&shadowed_links, &orphan_links)
            .await?;

        Ok((conflicts, skipped_unmatched))
    }

    async fn delete_library_file_and_cleanup_missing(&self, library_file_id: i64) -> AppResult<()> {
        if let Some(former_df) = self
            .media_library
            .delete_library_file(library_file_id)
            .await?
            && former_df.sync_state == DriveFileSyncState::Missing
            && !former_df.is_orphaned
        {
            self.media_library
                .delete_drive_file_by_id(former_df.id)
                .await?;
        }
        Ok(())
    }

    async fn build_local_sync_plan(
        &self,
        drive_gateways: &HashMap<String, LibraryGatewayHandle>,
    ) -> AppResult<SyncPlan> {
        let final_files = self.media_library.list_all_library_files().await?;
        let mapper = SyncPathMapper::new("", self.config.local_path.as_str());
        let local_root = self.config.local_path.trim_end_matches('/');

        let mut planned_files = Vec::new();
        let mut expected_dirs = HashSet::new();

        for lf in final_files {
            if !drive_gateways.contains_key(&lf.drive_file.drive_id) {
                continue;
            }
            match lf.library_file.file_role {
                LibraryFileRole::Video => {
                    let local_path = mapper.logical_rel_to_local_strm_path(
                        &lf.library_file.logical_rel_path,
                        &lf.library_file.extension,
                    );
                    collect_ancestor_dirs(&local_path, local_root, &mut expected_dirs);
                    planned_files.push(PlannedFile {
                        local_path,
                        kind: PlannedFileKind::Strm {
                            library_file_id: lf.library_file.id,
                            logical_rel_path: lf.library_file.logical_rel_path,
                        },
                    });
                }
                LibraryFileRole::Subtitle => {
                    let local_path =
                        mapper.logical_rel_to_local_path(&lf.library_file.logical_rel_path);
                    collect_ancestor_dirs(&local_path, local_root, &mut expected_dirs);
                    planned_files.push(PlannedFile {
                        local_path,
                        kind: PlannedFileKind::Subtitle {
                            drive_id: lf.drive_file.drive_id,
                            remote_file_id: lf.drive_file.remote_file_id,
                            remote_size: lf.library_file.size,
                        },
                    });
                }
            }
        }

        let local_entries = self
            .collect_local_nodes(self.config.local_path.as_str())
            .await?;

        Ok(build_sync_plan(
            planned_files,
            expected_dirs.into_iter().collect(),
            local_entries,
        ))
    }

    async fn collect_local_nodes(&self, root_dir: &str) -> AppResult<Vec<LocalNode>> {
        let mut stack = vec![root_dir.to_string()];
        let mut nodes = Vec::new();

        while let Some(current_dir) = stack.pop() {
            for entry in self.file_store.read_dir(current_dir.as_str()).await? {
                if entry.is_dir {
                    stack.push(entry.path.clone());
                }
                nodes.push(LocalNode {
                    path: entry.path,
                    is_dir: entry.is_dir,
                });
            }
        }

        Ok(nodes)
    }

    async fn execute_plan(
        &self,
        plan: SyncPlan,
        drive_gateways: &HashMap<String, LibraryGatewayHandle>,
        report: &mut SyncReport,
    ) -> AppResult<()> {
        let mut updates = Vec::new();
        let result = self
            .apply_plan(plan, drive_gateways, &mut updates, report)
            .await;
        notify_library_updates(self.notifier.as_ref(), &updates).await;
        result
    }

    async fn apply_plan(
        &self,
        plan: SyncPlan,
        drive_gateways: &HashMap<String, LibraryGatewayHandle>,
        updates: &mut Vec<LibraryMediaUpdate>,
        report: &mut SyncReport,
    ) -> AppResult<()> {
        for file in plan.files {
            let kind = match file.kind {
                PlannedFileKind::Strm {
                    library_file_id,
                    logical_rel_path,
                } => {
                    self.sync_strm_file(
                        &logical_rel_path,
                        library_file_id,
                        file.local_path.as_str(),
                    )
                    .await?
                }
                PlannedFileKind::Subtitle {
                    drive_id,
                    remote_file_id,
                    remote_size,
                } => {
                    let gateway = drive_gateways.get(&drive_id).ok_or_else(|| {
                        AppError::NotFound(format!("drive '{drive_id}' gateway not found"))
                    })?;
                    self.sync_subtitle_file(
                        gateway.as_ref(),
                        remote_file_id.as_str(),
                        remote_size,
                        file.local_path.as_str(),
                    )
                    .await?
                }
            };
            report.record_change(kind);
            if let Some(kind) = kind {
                updates.push(LibraryMediaUpdate {
                    path: file.local_path,
                    kind,
                });
            }
        }

        for stale_file in plan.stale_files {
            self.file_store.remove_file(stale_file.as_str()).await?;
            info!("Deleted stale local file: {stale_file}");
            report.deleted += 1;
            updates.push(LibraryMediaUpdate {
                path: stale_file,
                kind: LibraryMediaUpdateKind::Deleted,
            });
        }

        for stale_dir in plan.stale_dirs {
            self.file_store.remove_dir_all(stale_dir.as_str()).await?;
            info!("Deleted stale local directory: {stale_dir}");
            report.deleted += 1;
            updates.push(LibraryMediaUpdate {
                path: stale_dir,
                kind: LibraryMediaUpdateKind::Deleted,
            });
        }

        Ok(())
    }

    async fn sync_strm_file(
        &self,
        logical_rel_path: &str,
        library_file_id: i64,
        local_path: &str,
    ) -> AppResult<Option<LibraryMediaUpdateKind>> {
        let expected_url = self.build_media_file_strm_url(logical_rel_path, library_file_id);

        if let Some(existing) = self.file_store.read_to_string_if_exists(local_path).await? {
            if existing == expected_url {
                return Ok(None);
            }
            let legacy_rewrite = matches!(
                parse_strm_target(&existing),
                Some(StrmTarget::LegacyFile { .. })
            );
            self.file_store
                .write(local_path, expected_url.as_bytes())
                .await?;
            if legacy_rewrite {
                info!("Migrated legacy .strm file to media_file_id format: {local_path}");
            } else {
                info!("Strm file updated: {local_path}");
            }
            return Ok(Some(LibraryMediaUpdateKind::Modified));
        }

        self.file_store.ensure_parent_dir(local_path).await?;
        self.file_store
            .write(local_path, expected_url.as_bytes())
            .await?;
        info!("Strm file created: {local_path}");
        Ok(Some(LibraryMediaUpdateKind::Created))
    }

    async fn sync_subtitle_file(
        &self,
        gateway: &dyn super::ports::LibraryGateway,
        remote_file_id: &str,
        remote_size: u64,
        local_path: &str,
    ) -> AppResult<Option<LibraryMediaUpdateKind>> {
        if let Some(size) = self.file_store.metadata_len_if_exists(local_path).await? {
            if size == remote_size {
                return Ok(None);
            }
            gateway
                .download_library_file(remote_file_id, local_path)
                .await?;
            info!("Subtitle file updated: {local_path}");
            return Ok(Some(LibraryMediaUpdateKind::Modified));
        }

        self.file_store.ensure_parent_dir(local_path).await?;
        gateway
            .download_library_file(remote_file_id, local_path)
            .await?;
        info!("Subtitle file created: {local_path}");
        Ok(Some(LibraryMediaUpdateKind::Created))
    }
}

#[derive(Clone)]
struct CandidateEntry {
    drive_file: DriveFileRecord,
    parsed: ParsedLibraryDriveFile,
    drive_name: String,
    drive_priority: i32,
    config_order: usize,
    is_currently_bound: bool,
}

fn compare_candidates(a: &CandidateEntry, b: &CandidateEntry) -> std::cmp::Ordering {
    b.drive_file
        .size
        .cmp(&a.drive_file.size)
        .then_with(|| b.drive_priority.cmp(&a.drive_priority))
        .then_with(|| b.is_currently_bound.cmp(&a.is_currently_bound))
        .then_with(|| a.config_order.cmp(&b.config_order))
        .then_with(|| a.drive_file.drive_id.cmp(&b.drive_file.drive_id))
        .then_with(|| a.drive_file.id.cmp(&b.drive_file.id))
}

fn parse_drive_file_hash(provider: DriveProviderKind, raw: &str) -> Option<FileHash> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let hash_type = match provider {
        DriveProviderKind::Pan123 | DriveProviderKind::Quark => "md5",
        DriveProviderKind::Pan115 => "sha1",
    };
    FileHash::from_type_and_value(hash_type, trimmed)
}

pub(crate) fn slot_key_from_existing_record(
    lf: &LibraryFileWithDriveRecord,
) -> Option<LibrarySlotKey> {
    let season_episode = match lf.media_item.media_type {
        MediaType::Movie => None,
        MediaType::Tv => Some((lf.season_number?, lf.episode_number?)),
    };
    Some(match lf.library_file.file_role {
        LibraryFileRole::Video => LibrarySlotKey::Video {
            media_type: lf.media_item.media_type,
            tmdb_id: lf.media_item.tmdb_id,
            season_episode,
        },
        LibraryFileRole::Subtitle => LibrarySlotKey::Subtitle {
            media_type: lf.media_item.media_type,
            tmdb_id: lf.media_item.tmdb_id,
            season_episode,
            logical_rel_path: lf.library_file.logical_rel_path.clone(),
        },
    })
}

fn is_protected_existing_lf(
    lf: &LibraryFileWithDriveRecord,
    drive_meta: &HashMap<String, (usize, &RegisteredDrive)>,
    failed_drives: &HashSet<String>,
) -> bool {
    if failed_drives.contains(&lf.drive_file.drive_id) {
        return true;
    }
    lf.drive_file.sync_state == DriveFileSyncState::Active
        && lf.drive_file.sync_generation.is_none()
        && drive_meta.contains_key(&lf.drive_file.drive_id)
}

fn library_file_matches_winner(
    existing: &LibraryFileWithDriveRecord,
    winner: &CandidateEntry,
) -> bool {
    existing.library_file.active_drive_file_id == winner.drive_file.id
        && existing.library_file.logical_rel_path == winner.parsed.logical_rel_path
        && existing.library_file.file_name == winner.parsed.file_name
        && existing.library_file.extension == winner.parsed.extension
        && existing.library_file.size == winner.drive_file.size
        && existing.library_file.hash == winner.drive_file.hash
        && existing.library_file.subtitle_lang == winner.parsed.subtitle_lang
        && existing.library_file.resolution == winner.parsed.resolution
        && existing.library_file.quality == winner.parsed.quality
        && existing.library_file.video_codec == winner.parsed.video_codec
        && existing.library_file.audio_codec == winner.parsed.audio_codec
        && existing.library_file.hdr == winner.parsed.hdr
        && existing.library_file.release_group == winner.parsed.release_group
        && existing.media_item.title == winner.parsed.media_item.title
        && existing.media_item.year == winner.parsed.media_item.year
        && existing.media_item.category == winner.parsed.media_item.category
        && existing.media_item.subcategory == winner.parsed.media_item.subcategory
        && existing.media_item.library_dir_rel_path == winner.parsed.media_item.library_dir_rel_path
}

fn build_commit_input(winner: &CandidateEntry) -> CommitLibraryFileInput {
    CommitLibraryFileInput {
        media_item: MediaItemUpsert {
            media_type: winner.parsed.media_item.media_type,
            tmdb_id: winner.parsed.media_item.tmdb_id,
            title: winner.parsed.media_item.title.clone(),
            original_title: None,
            year: winner.parsed.media_item.year.clone(),
            category: winner.parsed.media_item.category.clone(),
            subcategory: winner.parsed.media_item.subcategory.clone(),
            library_dir_rel_path: winner.parsed.media_item.library_dir_rel_path.clone(),
        },
        episode: winner.parsed.episode.as_ref().map(|ep| EpisodeSlotInput {
            season_number: ep.season_number,
            season_rel_path: ep.season_rel_path.clone(),
            episode_number: ep.episode_number,
            second_episode_number: ep.second_episode_number,
        }),
        drive_file: DriveFileUpsert {
            drive_id: winner.drive_file.drive_id.clone(),
            remote_file_id: winner.drive_file.remote_file_id.clone(),
            parent_remote_file_id: winner.drive_file.parent_remote_file_id.clone(),
            file_name: winner.drive_file.file_name.clone(),
            remote_path: winner.drive_file.remote_path.clone(),
            is_dir: false,
            size: winner.drive_file.size,
            hash: winner.drive_file.hash.clone(),
            provider_meta_json: winner.drive_file.provider_meta_json.clone(),
        },
        library_file: LibraryFileMetadataInput {
            file_role: winner.parsed.file_role,
            subtitle_lang: winner.parsed.subtitle_lang.clone(),
            logical_rel_path: winner.parsed.logical_rel_path.clone(),
            file_name: winner.parsed.file_name.clone(),
            extension: winner.parsed.extension.clone(),
            resolution: winner.parsed.resolution.clone(),
            quality: winner.parsed.quality.clone(),
            video_codec: winner.parsed.video_codec.clone(),
            audio_codec: winner.parsed.audio_codec.clone(),
            hdr: winner.parsed.hdr.clone(),
            release_group: winner.parsed.release_group.clone(),
        },
    }
}

fn collect_ancestor_dirs(local_file_path: &str, local_root: &str, expected: &mut HashSet<String>) {
    let mut current = std::path::Path::new(local_file_path).parent();
    while let Some(dir) = current {
        let dir_str = dir.to_string_lossy().into_owned();
        let trimmed = dir_str.trim_end_matches('/');
        if trimmed.is_empty() || trimmed == local_root {
            break;
        }
        expected.insert(trimmed.to_owned());
        current = dir.parent();
    }
}

#[cfg(test)]
#[path = "sync_strm_tests.rs"]
mod tests;
