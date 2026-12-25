import { ApiError, fetchJson, jsonInit, requestJson, requestVoid } from './client';
import type { DriveProviderKind } from './settings';

// ── Media dirs ──

export interface MediaDriveBadge {
  drive_id: string;
  drive_name: string;
  provider?: DriveProviderKind;
}

export interface MediaDirItem {
  dir_id: string;
  display_name: string;
  deletable: boolean;
  relative_path?: string;
  media_item_id?: number;
  media_type?: 'movie' | 'tv';
  tmdb_id?: number;
  title?: string;
  year?: string;
  library_file_count?: number;
  drive_ids?: string[];
  drives?: MediaDriveBadge[];
}

export interface MediaDirPage {
  items: MediaDirItem[];
}

export interface MediaDirDeleteItem {
  dir_id?: string;
  relative_path?: string;
  media_item_id?: number;
  media_type?: 'movie' | 'tv';
  tmdb_id?: number;
}

export async function listMediaDirs(parentId?: string | null): Promise<MediaDirPage> {
  const params = new URLSearchParams();
  if (parentId != null && parentId !== '') params.set('parent_id', parentId);
  const qs = params.toString();
  return fetchJson<MediaDirPage>(qs ? `/api/media-dirs?${qs}` : '/api/media-dirs');
}

export async function searchMediaDirs(keyword: string): Promise<MediaDirPage> {
  const params = new URLSearchParams({ q: keyword });
  return fetchJson<MediaDirPage>(`/api/media-dirs?${params.toString()}`);
}

export async function deleteMediaDirs(items: MediaDirDeleteItem[]): Promise<void> {
  return requestVoid('/api/media-dirs/delete', jsonInit('POST', { items }));
}

// ── Library sync ──

export type LibrarySyncStatusName = 'idle' | 'running' | 'succeeded' | 'failed';

export interface DriveSyncOutcome {
  drive_id: string;
  drive_name: string;
  provider?: DriveProviderKind;
  priority: number;
  status: LibrarySyncStatusName;
  started_at?: string | null;
  finished_at?: string | null;
  scanned_files: number;
  scanned_dirs?: number;
  upserted_files: number;
  pruned_files: number;
  strm_created?: number;
  strm_modified?: number;
  strm_deleted?: number;
  strm_unchanged?: number;
  skipped_unmatched?: number;
  error?: string | null;
}

export interface MediaConflictCandidate {
  drive_id: string;
  drive_name: string;
  drive_priority: number;
  remote_path: string;
  size: number;
}

export interface MediaSyncConflict {
  media_type: 'movie' | 'tv';
  tmdb_id: number;
  season_number: number | null;
  episode_number: number | null;
  file_role: 'video' | 'subtitle';
  winner_drive_id: string;
  winner_logical_rel_path: string;
  winner_size: number;
  candidates: MediaConflictCandidate[];
}

export interface LibrarySyncStatus {
  status: LibrarySyncStatusName;
  started_at: string | null;
  finished_at: string | null;
  target_drive_id?: string | null;
  created: number;
  modified: number;
  deleted: number;
  unchanged: number;
  skipped_unmatched?: number;
  conflict_count?: number;
  shadowed_count?: number;
  orphan_count?: number;
  conflicts?: MediaSyncConflict[];
  drives?: DriveSyncOutcome[];
  error?: string;
}

export async function getLibrarySync(): Promise<LibrarySyncStatus> {
  return fetchJson<LibrarySyncStatus>('/api/library/sync');
}

export async function startLibrarySync(driveId?: string): Promise<LibrarySyncStatus> {
  const init: RequestInit = driveId ? jsonInit('POST', { drive_id: driveId }) : { method: 'POST' };
  const res = await fetch('/api/library/sync', init);
  if (res.ok || res.status === 409) {
    return (await res.json()) as LibrarySyncStatus;
  }
  const body = await res.text();
  throw new ApiError(res.status, body);
}

// ── Library workbench ──

export type CatalogAnomalyFilter = 'all' | 'shadowed' | 'orphaned' | 'any';
export type CatalogSort = 'updated_desc' | 'title_asc' | 'year_desc' | 'size_desc' | 'files_desc';

export interface CatalogQueryParams {
  q?: string;
  media_type?: 'movie' | 'tv' | '';
  category?: string;
  drive_id?: string;
  anomaly?: CatalogAnomalyFilter;
  sort?: CatalogSort;
  page?: number;
  page_size?: number;
}

export interface CatalogSummaryCounts {
  total_items: number;
  movie_count: number;
  tv_count: number;
  shadowed_item_count: number;
  orphaned_item_count: number;
  shadowed_file_count: number;
  orphaned_file_count: number;
}

export interface CatalogItemSummary {
  media_item_id: number;
  media_type: 'movie' | 'tv';
  tmdb_id: number;
  title: string;
  original_title: string | null;
  year: string | null;
  category: string | null;
  subcategory: string | null;
  library_dir_rel_path: string;
  drives: MediaDriveBadge[];
  library_file_count: number;
  season_count: number;
  episode_count: number;
  total_size: number;
  resolutions: string[];
  video_codecs: string[];
  hdr_formats: string[];
  shadowed_count: number;
  orphaned_count: number;
  updated_at: string;
}

export interface CatalogPage {
  items: CatalogItemSummary[];
  total: number;
  page: number;
  page_size: number;
  total_pages: number;
  categories: string[];
  summary: CatalogSummaryCounts;
}

export interface ShadowedDriveFileView {
  drive_file_id: number;
  drive_id: string;
  drive_name: string;
  provider?: DriveProviderKind;
  remote_file_id: string;
  remote_path: string;
  file_name: string;
  size: number;
  updated_at: string;
  winner_library_file_id: number;
  winner_drive_id: string;
  winner_drive_name: string;
  winner_remote_path: string;
  winner_size: number;
  media_item_id: number;
  media_type: 'movie' | 'tv';
  tmdb_id: number;
  media_title: string;
  season_number: number | null;
  episode_number: number | null;
  file_role: 'video' | 'subtitle';
}

export interface OrphanedDriveFileView {
  drive_file_id: number;
  drive_id: string;
  drive_name: string;
  provider?: DriveProviderKind;
  remote_file_id: string;
  remote_path: string;
  file_name: string;
  size: number;
  orphaned_reason: string | null;
  updated_at: string;
  media_item_id: number | null;
  media_type: 'movie' | 'tv' | null;
  tmdb_id: number | null;
  media_title: string | null;
  season_number: number | null;
  episode_number: number | null;
}

export interface LibraryFileDetailView {
  library_file_id: number;
  file_role: 'video' | 'subtitle';
  subtitle_lang: string | null;
  file_name: string;
  logical_rel_path: string;
  strm_rel_path: string;
  playback_url: string | null;
  extension: string;
  size: number;
  resolution: string | null;
  quality: string | null;
  video_codec: string | null;
  audio_codec: string | null;
  hdr: string | null;
  release_group: string | null;
  drive_file_id: number;
  drive_id: string;
  drive_name: string;
  provider?: DriveProviderKind;
  remote_file_id: string;
  remote_path: string;
  sync_state: 'active' | 'missing';
  shadowed_files: ShadowedDriveFileView[];
}

export interface MediaEpisodeDetailView {
  id: number;
  season_number: number;
  episode_number: number;
  second_episode_number: number | null;
  files: LibraryFileDetailView[];
}

export interface MediaSeasonDetailView {
  id: number;
  season_number: number;
  rel_path: string;
  episodes: MediaEpisodeDetailView[];
}

export interface MediaItemDetailView {
  media_item_id: number;
  media_type: 'movie' | 'tv';
  tmdb_id: number;
  title: string;
  original_title: string | null;
  year: string | null;
  category: string | null;
  subcategory: string | null;
  library_dir_rel_path: string;
  created_at: string;
  updated_at: string;
  drives: MediaDriveBadge[];
  total_size: number;
  movie_files: LibraryFileDetailView[];
  seasons: MediaSeasonDetailView[];
  orphaned_files: OrphanedDriveFileView[];
}

export interface LibraryAnomaliesView {
  shadowed_files: ShadowedDriveFileView[];
  orphaned_files: OrphanedDriveFileView[];
}

export interface PlaybackProbeResult {
  library_file_id: number;
  ok: boolean;
  http_status: number;
  latency_ms: number;
  drive_id: string;
  drive_name: string;
  redacted_url: string | null;
  error: string | null;
}

export async function listLibraryItems(query: CatalogQueryParams = {}): Promise<CatalogPage> {
  const params = new URLSearchParams();
  if (query.q && query.q.trim()) params.set('q', query.q.trim());
  if (query.media_type) params.set('media_type', query.media_type);
  if (query.category) params.set('category', query.category);
  if (query.drive_id) params.set('drive_id', query.drive_id);
  if (query.anomaly && query.anomaly !== 'all') params.set('anomaly', query.anomaly);
  if (query.sort && query.sort !== 'updated_desc') params.set('sort', query.sort);
  if (query.page && query.page > 1) params.set('page', String(query.page));
  if (query.page_size && query.page_size !== 24) params.set('page_size', String(query.page_size));
  const qs = params.toString();
  return fetchJson<CatalogPage>(qs ? `/api/library/items?${qs}` : '/api/library/items');
}

export async function getLibraryItemDetail(id: number): Promise<MediaItemDetailView> {
  return fetchJson<MediaItemDetailView>(`/api/library/items/${encodeURIComponent(id)}`);
}

export async function deleteLibraryItem(id: number): Promise<void> {
  return requestVoid(`/api/library/items/${encodeURIComponent(id)}`, { method: 'DELETE' });
}

export async function deleteLibrarySeason(id: number, seasonNumber: number): Promise<void> {
  return requestVoid(
    `/api/library/items/${encodeURIComponent(id)}/seasons/${encodeURIComponent(seasonNumber)}`,
    { method: 'DELETE' },
  );
}

export async function deleteLibraryEpisode(
  id: number,
  seasonNumber: number,
  episodeNumber: number,
): Promise<void> {
  return requestVoid(
    `/api/library/items/${encodeURIComponent(id)}/seasons/${encodeURIComponent(seasonNumber)}/episodes/${encodeURIComponent(episodeNumber)}`,
    { method: 'DELETE' },
  );
}

export async function getLibraryAnomalies(): Promise<LibraryAnomaliesView> {
  return fetchJson<LibraryAnomaliesView>('/api/library/anomalies');
}

export async function cleanupOrphanDriveFile(driveFileId: number, dbOnly = false): Promise<void> {
  return requestVoid(
    `/api/library/anomalies/orphans/${encodeURIComponent(driveFileId)}/cleanup`,
    jsonInit('POST', { db_only: dbOnly }),
  );
}

export async function deleteShadowedDriveFile(driveFileId: number): Promise<void> {
  return requestVoid(
    `/api/library/anomalies/shadowed/${encodeURIComponent(driveFileId)}`,
    { method: 'DELETE' },
  );
}

export async function probeLibraryFile(
  libraryFileId: number,
  userAgent?: string,
): Promise<PlaybackProbeResult> {
  const init: RequestInit = userAgent && userAgent.trim()
    ? jsonInit('POST', { user_agent: userAgent.trim() })
    : { method: 'POST' };
  return requestJson<PlaybackProbeResult>(
    `/api/library/files/${encodeURIComponent(libraryFileId)}/probe`,
    init,
  );
}
