export interface ImportRecordPage {
  items: ImportListItem[];
  next_cursor: number | null;
}

export interface ImportRecordError {
  kind: string;
  message: string;
}

export interface ImportListItem {
  id: number;
  source_kind: string;
  source: string;
  status: string;
  title: string;
  year: string;
  season?: number;
  episode_summary?: string;
  total_size: number;
  cost_ms: number;
  created_at: string;
  finished_at: string | null;
  error?: ImportRecordError | null;
}

export interface ImportEpisodeOutcome {
  episode: number;
  succeeded: boolean;
}

export type ImportSummaryItem =
  | {
      type: 'movie';
      title: string;
      year: string;
      size: number;
      cost_ms: number;
      succeeded: boolean;
    }
  | {
      type: 'tv';
      name: string;
      year: string;
      season: number;
      episodes: ImportEpisodeOutcome[];
      missing_episodes: number[];
      max_episode_number: number;
      number_of_episodes: number;
      total_size: number;
      cost_ms: number;
    }
  | {
      type: 'skipped';
      files: string[];
    };

export interface ImportSummary {
  items: ImportSummaryItem[];
  total_size: number;
  total_cost_ms: number;
  skipped_files: string[];
}

export interface ImportDetail {
  id: number;
  source_kind: string;
  source: string;
  status: string;
  summary: ImportSummary | null;
  error: ImportRecordError | null;
  created_at: string;
  updated_at: string;
  finished_at: string | null;
}

export interface ListImportsFilter {
  status?: string;
  source_kind?: string;
  since?: string;
  until?: string;
  cursor?: number;
  limit?: number;
}

export class ApiError extends Error {
  readonly status: number;
  readonly body: string;
  constructor(status: number, body: string) {
    super(`HTTP ${status}: ${body}`);
    this.status = status;
    this.body = body;
    this.name = 'ApiError';
  }
}

async function fetchJson<T>(url: string): Promise<T> {
  const res = await fetch(url);
  if (!res.ok) {
    const body = await res.text();
    throw new ApiError(res.status, body);
  }
  return (await res.json()) as T;
}

export async function listImports(filter: ListImportsFilter): Promise<ImportRecordPage> {
  const params = new URLSearchParams();
  if (filter.status) params.set('status', filter.status);
  if (filter.source_kind) params.set('source_kind', filter.source_kind);
  if (filter.since) params.set('since', filter.since);
  if (filter.until) params.set('until', filter.until);
  if (filter.cursor !== undefined) params.set('cursor', String(filter.cursor));
  if (filter.limit !== undefined) params.set('limit', String(filter.limit));
  const qs = params.toString();
  return fetchJson<ImportRecordPage>(qs ? `/api/imports?${qs}` : '/api/imports');
}

export async function getImport(id: number): Promise<ImportDetail> {
  return fetchJson<ImportDetail>(`/api/imports/${encodeURIComponent(id)}`);
}

export interface FileSearchPage {
  items: FileSearchItem[];
}

export interface FileSearchItem {
  id: number;
  size: number;
  hash_type: string;
  hash_value: string;
  locations: FileLocation[];
}

export interface FileLocation {
  file_name: string;
  file_path: string;
  descriptions: string[];
}

export async function searchFiles(keyword: string, limit: number): Promise<FileSearchPage> {
  const params = new URLSearchParams();
  if (keyword) params.set('q', keyword);
  params.set('limit', String(limit));
  return fetchJson<FileSearchPage>(`/api/files?${params.toString()}`);
}

export interface ImportFileResult {
  id: number;
  status: string;
  title?: string;
  year?: string;
  size?: number;
  error?: string;
  summary?: ImportSummary;
}

export interface ImportFilesResponse {
  results: ImportFileResult[];
}

export async function importFiles(ids: number[]): Promise<ImportFilesResponse> {
  const res = await fetch('/api/files/import', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ ids }),
  });
  if (!res.ok) {
    const body = await res.text();
    throw new ApiError(res.status, body);
  }
  return (await res.json()) as ImportFilesResponse;
}

export interface ShareImportResult {
  url: string;
  status: string;
  title?: string;
  year?: string;
  size?: number;
  summary?: ImportSummary;
  error?: string;
}

export async function importShareUrl(url: string, description?: string): Promise<ShareImportResult> {
  const payload: { url: string; description?: string } = { url };
  if (description) payload.description = description;
  const res = await fetch('/api/shares/import', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  });
  if (!res.ok) {
    const body = await res.text();
    throw new ApiError(res.status, body);
  }
  return (await res.json()) as ShareImportResult;
}


export interface CommunityThreadPage {
  items: CommunityThread[];
}

export interface CommunityThread {
  tid: number;
  title: string;
  tags: string[];
  author: string;
  posted_at: string;
  comments: number;
  likes: number;
  url: string;
}

export async function searchCommunityThreads(keyword: string, limit: number): Promise<CommunityThreadPage> {
  const params = new URLSearchParams();
  if (keyword) params.set('q', keyword);
  params.set('limit', String(limit));
  return fetchJson<CommunityThreadPage>(`/api/community/threads?${params.toString()}`);
}

export interface CommunityImportResult {
  tid: number;
  thread_title: string;
  share_url?: string;
  status: string;
  title?: string;
  year?: string;
  size?: number;
  summary?: ImportSummary;
  error?: string;
}

export interface CommunityImportResponse {
  results: CommunityImportResult[];
}

export async function importCommunityThreads(tids: number[]): Promise<CommunityImportResponse> {
  const res = await fetch('/api/community/threads/import', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ tids }),
  });
  if (!res.ok) {
    const body = await res.text();
    throw new ApiError(res.status, body);
  }
  return (await res.json()) as CommunityImportResponse;
}

// ── Subscriptions ──

export interface SubscriptionItem {
  id: number;
  tmdb_id: number;
  media_type: string;
  title_zh: string | null;
  title_en: string | null;
  year: string | null;
  poster_path: string | null;
  overview: string | null;
  create_time: string;
  update_time: string;
}

export interface SubscriptionListResponse {
  items: SubscriptionItem[];
}

export interface CandidateItem {
  tmdb_id: number;
  media_type: string;
  title: string;
  original_title: string;
  year: string | null;
  poster_path: string | null;
  overview: string | null;
}

export interface CandidatesResponse {
  candidates: CandidateItem[];
}

export interface CreateSubscriptionInput {
  tmdb_id: number;
  media_type: string;
  title_zh?: string;
  title_en?: string;
  year?: string;
  poster_path?: string;
  overview?: string;
}

export async function listSubscriptions(): Promise<SubscriptionListResponse> {
  return fetchJson<SubscriptionListResponse>('/api/subscriptions');
}

export async function searchCandidates(query: string): Promise<CandidatesResponse> {
  const params = new URLSearchParams({ query });
  return fetchJson<CandidatesResponse>(`/api/subscriptions/candidates?${params.toString()}`);
}

export async function createSubscription(input: CreateSubscriptionInput): Promise<{ id: number }> {
  const res = await fetch('/api/subscriptions', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(input),
  });
  if (!res.ok) {
    const body = await res.text();
    throw new ApiError(res.status, body);
  }
  return (await res.json()) as { id: number };
}

export async function deleteSubscription(id: number): Promise<void> {
  const res = await fetch(`/api/subscriptions/${encodeURIComponent(id)}`, {
    method: 'DELETE',
  });
  if (!res.ok) {
    const body = await res.text();
    throw new ApiError(res.status, body);
  }
}

export interface SubscriptionRescanResult {
  status: string;
  title?: string;
  year?: string;
  size?: number;
  summary?: ImportSummary;
  error?: string;
}

export async function rescanSubscription(id: number): Promise<SubscriptionRescanResult> {
  const res = await fetch(`/api/subscriptions/${encodeURIComponent(id)}/rescan`, {
    method: 'POST',
  });
  if (!res.ok) {
    const body = await res.text();
    throw new ApiError(res.status, body);
  }
  return (await res.json()) as SubscriptionRescanResult;
}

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
  const res = await fetch('/api/media-dirs/delete', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ items }),
  });
  if (!res.ok) {
    const body = await res.text();
    throw new ApiError(res.status, body);
  }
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
  const init: RequestInit = driveId
    ? {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ drive_id: driveId }),
      }
    : { method: 'POST' };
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
  const res = await fetch(`/api/library/items/${encodeURIComponent(id)}`, { method: 'DELETE' });
  if (!res.ok) {
    throw new ApiError(res.status, await res.text());
  }
}

export async function deleteLibrarySeason(id: number, seasonNumber: number): Promise<void> {
  const res = await fetch(
    `/api/library/items/${encodeURIComponent(id)}/seasons/${encodeURIComponent(seasonNumber)}`,
    { method: 'DELETE' },
  );
  if (!res.ok) {
    throw new ApiError(res.status, await res.text());
  }
}

export async function deleteLibraryEpisode(
  id: number,
  seasonNumber: number,
  episodeNumber: number,
): Promise<void> {
  const res = await fetch(
    `/api/library/items/${encodeURIComponent(id)}/seasons/${encodeURIComponent(seasonNumber)}/episodes/${encodeURIComponent(episodeNumber)}`,
    { method: 'DELETE' },
  );
  if (!res.ok) {
    throw new ApiError(res.status, await res.text());
  }
}

export async function getLibraryAnomalies(): Promise<LibraryAnomaliesView> {
  return fetchJson<LibraryAnomaliesView>('/api/library/anomalies');
}

export async function cleanupOrphanDriveFile(driveFileId: number, dbOnly = false): Promise<void> {
  const res = await fetch(
    `/api/library/anomalies/orphans/${encodeURIComponent(driveFileId)}/cleanup`,
    {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ db_only: dbOnly }),
    },
  );
  if (!res.ok) {
    throw new ApiError(res.status, await res.text());
  }
}

export async function deleteShadowedDriveFile(driveFileId: number): Promise<void> {
  const res = await fetch(
    `/api/library/anomalies/shadowed/${encodeURIComponent(driveFileId)}`,
    { method: 'DELETE' },
  );
  if (!res.ok) {
    throw new ApiError(res.status, await res.text());
  }
}

export async function probeLibraryFile(
  libraryFileId: number,
  userAgent?: string,
): Promise<PlaybackProbeResult> {
  const init: RequestInit = userAgent && userAgent.trim()
    ? {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ user_agent: userAgent.trim() }),
      }
    : { method: 'POST' };
  const res = await fetch(`/api/library/files/${encodeURIComponent(libraryFileId)}/probe`, init);
  if (!res.ok) {
    throw new ApiError(res.status, await res.text());
  }
  return (await res.json()) as PlaybackProbeResult;
}

// ── Config & Settings ──

export interface SecretStatus {
  configured: boolean;
  preview: string | null;
}

export type SecretUpdate =
  | { action: 'keep' }
  | { action: 'set'; value: string }
  | { action: 'clear' };

export type DriveProviderKind = 'pan123' | 'pan115' | 'quark';

export interface DriveConfigBase {
  id: string;
  name: string;
  enabled: boolean;
  priority: number;
  remote_path: string;
}

export type DriveConfigView =
  | (DriveConfigBase & {
      provider: 'pan123';
      username: string;
      password: SecretStatus;
      auth_server_base_url: string;
    })
  | (DriveConfigBase & {
      provider: 'pan115';
      client_id: string;
      refresh_token: SecretStatus;
      cookie: SecretStatus;
    })
  | (DriveConfigBase & {
      provider: 'quark';
      cookie: SecretStatus;
      refresh_token: SecretStatus;
      device_id: string;
      tv_auth_server_base_url: string;
    });

export type Pan123DriveConfigView = Extract<DriveConfigView, { provider: 'pan123' }>;

export interface DriveListResponse {
  drives: DriveConfigView[];
}

export interface DrivePatch {
  id?: string;
  name: string;
  provider: DriveProviderKind;
  enabled?: boolean;
  priority?: number;
  remote_path: string;
  username?: string;
  password?: SecretUpdate;
  auth_server_base_url?: string | null;
  client_id?: string;
  refresh_token?: SecretUpdate;
  cookie?: SecretUpdate;
  device_id?: string;
  tv_auth_server_base_url?: string | null;
}

export interface Pan115ParserConfigView {
  request_interval_ms: number;
}

export interface SourceParsersConfigView {
  pan115: Pan115ParserConfigView;
}

export interface TelegramSourceConfigView {
  enabled: boolean;
  bot_token: SecretStatus;
  user_id: number;
  api_url: string | null;
}

export type SourceSiteProviderKind = 'pan1';

export interface Pan1SiteConfigView {
  id: string;
  name: string;
  enabled: boolean;
  provider: 'pan1';
  base_url: string;
  cookie: SecretStatus;
  reply_message: string;
}

export type SourceSiteView = Pan1SiteConfigView;

export interface SourceSiteListResponse {
  sites: SourceSiteView[];
}

export interface SourceSitePatch {
  id?: string;
  name: string;
  provider: SourceSiteProviderKind;
  enabled?: boolean;
  base_url?: string;
  cookie?: SecretUpdate;
  reply_message?: string;
}

export interface SourcesConfigView {
  telegram: TelegramSourceConfigView;
  sites: SourceSiteView[];
  parsers: SourceParsersConfigView;
}

export type NotificationProviderKind = 'telegram' | 'ntfy';

export interface TelegramNotificationChannelView {
  id: string;
  name: string;
  enabled: boolean;
  provider: 'telegram';
  use_source_bot: boolean;
  bot_token: SecretStatus;
  chat_id: number;
  api_url: string | null;
}

export interface NtfyNotificationChannelView {
  id: string;
  name: string;
  enabled: boolean;
  provider: 'ntfy';
  server_url: string;
  topic: string;
  token: SecretStatus;
  username: string;
  password: SecretStatus;
  title: string;
  priority: number;
  tags: string[];
}

export type NotificationChannelView =
  | TelegramNotificationChannelView
  | NtfyNotificationChannelView;

export interface NotificationListResponse {
  notifications: NotificationChannelView[];
}

export interface NotificationChannelPatch {
  id?: string;
  name: string;
  provider: NotificationProviderKind;
  enabled?: boolean;
  use_source_bot?: boolean;
  bot_token?: SecretUpdate;
  chat_id?: number;
  api_url?: string | null;
  server_url?: string;
  topic?: string;
  token?: SecretUpdate;
  username?: string;
  password?: SecretUpdate;
  title?: string;
  priority?: number;
  tags?: string[];
}

export interface TmdbConfigView {
  api_key: SecretStatus;
}

export interface LlmConfigView {
  api_key: SecretStatus;
  base_url: string;
  model: string;
}

export interface MetadataConfigView {
  tmdb: TmdbConfigView;
  llm: LlmConfigView;
}

export interface EmbyPathMapping {
  local_prefix: string;
  emby_prefix: string;
}

export interface EmbyNotifyConfigView {
  enable: boolean;
  path_mapping: EmbyPathMapping;
}

export interface EmbyProxyConfigView {
  enable: boolean;
  host: string;
  port: number;
}

export interface EmbyConfigView {
  server_url: string | null;
  api_key: SecretStatus;
  notify: EmbyNotifyConfigView;
  proxy: EmbyProxyConfigView;
}

export interface MediaServerConfigView {
  host: string;
  port: number;
  advertise_base_url: string | null;
  effective_advertise_base_url: string;
  strm_path_prefix: string;
}

export interface MediaConfigView {
  local_path: string;
  server: MediaServerConfigView;
  emby: EmbyConfigView;
}

export interface ConsoleConfigView {
  enable: boolean;
  host: string;
  port: number;
  readonly: boolean;
}

export interface ConfigSectionsView {
  drives: DriveConfigView[];
  sources: SourcesConfigView;
  notifications: NotificationChannelView[];
  metadata: MetadataConfigView;
  media: MediaConfigView;
  console: ConsoleConfigView;
}

export interface ConfigResponse {
  config_path: string;
  pending_restart_sections: string[];
  readonly_sections: string[];
  sections: ConfigSectionsView;
}

export type EditableConfigSection =
  | 'drives'
  | 'sources.telegram'
  | 'sources.sites'
  | 'sources.parsers'
  | 'notifications'
  | 'metadata'
  | 'media.local'
  | 'media.server'
  | 'media.emby';

export interface ConfigSectionUpdateMap {
  drives: {
    drives: DrivePatch[];
  };
  'sources.telegram': {
    enabled: boolean;
    bot_token: SecretUpdate;
    user_id: number;
    api_url: string | null;
  };
  'sources.sites': {
    sites: SourceSitePatch[];
  };
  'sources.parsers': {
    pan115: {
      request_interval_ms: number;
    };
  };
  notifications: {
    notifications: NotificationChannelPatch[];
  };
  metadata: {
    tmdb: {
      api_key: SecretUpdate;
    };
    llm: {
      api_key: SecretUpdate;
      base_url: string;
      model: string;
    };
  };
  'media.local': {
    local_path: string;
  };
  'media.server': {
    host: string;
    port: number;
    advertise_base_url: string | null;
    strm_path_prefix: string;
  };
  'media.emby': {
    server_url: string | null;
    api_key: SecretUpdate;
    notify: {
      enable: boolean;
      path_mapping: EmbyPathMapping;
    };
    proxy: {
      enable: boolean;
      host: string;
      port: number;
    };
  };
}

export async function getConfig(): Promise<ConfigResponse> {
  return fetchJson<ConfigResponse>('/api/config');
}

export async function updateConfigSection<K extends EditableConfigSection>(
  section: K,
  payload: ConfigSectionUpdateMap[K],
): Promise<ConfigResponse> {
  const res = await fetch(`/api/config/${encodeURIComponent(section)}`, {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  });
  if (!res.ok) {
    const body = await res.text();
    throw new ApiError(res.status, body);
  }
  return (await res.json()) as ConfigResponse;
}

export async function listDrives(): Promise<DriveListResponse> {
  return fetchJson<DriveListResponse>('/api/drives');
}

export async function createDrive(payload: DrivePatch): Promise<ConfigResponse> {
  const res = await fetch('/api/drives', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  });
  if (!res.ok) {
    const body = await res.text();
    throw new ApiError(res.status, body);
  }
  return (await res.json()) as ConfigResponse;
}

export async function updateDrive(driveId: string, payload: DrivePatch): Promise<ConfigResponse> {
  const res = await fetch(`/api/drives/${encodeURIComponent(driveId)}`, {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  });
  if (!res.ok) {
    const body = await res.text();
    throw new ApiError(res.status, body);
  }
  return (await res.json()) as ConfigResponse;
}

export async function deleteDrive(driveId: string): Promise<ConfigResponse> {
  const res = await fetch(`/api/drives/${encodeURIComponent(driveId)}`, {
    method: 'DELETE',
  });
  if (!res.ok) {
    const body = await res.text();
    throw new ApiError(res.status, body);
  }
  return (await res.json()) as ConfigResponse;
}

export async function reorderDrives(driveIds: string[]): Promise<ConfigResponse> {
  const res = await fetch('/api/drives/reorder', {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ drive_ids: driveIds }),
  });
  if (!res.ok) {
    const body = await res.text();
    throw new ApiError(res.status, body);
  }
  return (await res.json()) as ConfigResponse;
}

// ── Source Sites & Notification Channels CRUD ──

export async function listSourceSites(): Promise<SourceSiteListResponse> {
  return fetchJson<SourceSiteListResponse>('/api/sources/sites');
}

export async function createSourceSite(payload: SourceSitePatch): Promise<ConfigResponse> {
  const res = await fetch('/api/sources/sites', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  });
  if (!res.ok) {
    const body = await res.text();
    throw new ApiError(res.status, body);
  }
  return (await res.json()) as ConfigResponse;
}

export async function updateSourceSite(
  siteId: string,
  payload: SourceSitePatch,
): Promise<ConfigResponse> {
  const res = await fetch(`/api/sources/sites/${encodeURIComponent(siteId)}`, {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  });
  if (!res.ok) {
    const body = await res.text();
    throw new ApiError(res.status, body);
  }
  return (await res.json()) as ConfigResponse;
}

export async function deleteSourceSite(siteId: string): Promise<ConfigResponse> {
  const res = await fetch(`/api/sources/sites/${encodeURIComponent(siteId)}`, {
    method: 'DELETE',
  });
  if (!res.ok) {
    const body = await res.text();
    throw new ApiError(res.status, body);
  }
  return (await res.json()) as ConfigResponse;
}

export async function listNotifications(): Promise<NotificationListResponse> {
  return fetchJson<NotificationListResponse>('/api/notifications');
}

export async function createNotification(
  payload: NotificationChannelPatch,
): Promise<ConfigResponse> {
  const res = await fetch('/api/notifications', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  });
  if (!res.ok) {
    const body = await res.text();
    throw new ApiError(res.status, body);
  }
  return (await res.json()) as ConfigResponse;
}

export async function updateNotification(
  channelId: string,
  payload: NotificationChannelPatch,
): Promise<ConfigResponse> {
  const res = await fetch(`/api/notifications/${encodeURIComponent(channelId)}`, {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(payload),
  });
  if (!res.ok) {
    const body = await res.text();
    throw new ApiError(res.status, body);
  }
  return (await res.json()) as ConfigResponse;
}

export async function deleteNotification(channelId: string): Promise<ConfigResponse> {
  const res = await fetch(`/api/notifications/${encodeURIComponent(channelId)}`, {
    method: 'DELETE',
  });
  if (!res.ok) {
    const body = await res.text();
    throw new ApiError(res.status, body);
  }
  return (await res.json()) as ConfigResponse;
}

// ── Drive Auth (per-drive) ──

export type DriveAuthorizationState =
  | 'unconfigured'
  | 'unauthorized'
  | 'authorized'
  | 'expired';

export type DriveAuthActionKind = 'test' | 'reauthorize';

export interface DriveAuthLastCheck {
  action: DriveAuthActionKind;
  ok: boolean;
  checked_at: string;
  message: string;
  error: string | null;
  root_entry_count: number | null;
}

export interface DriveAuthStatus {
  credentials_configured: boolean;
  status: DriveAuthorizationState;
  expires_at: string | null;
  has_refresh_token: boolean;
  has_cookie: boolean;
  last_check: DriveAuthLastCheck | null;
}

export type DriveQrAuthMode = 'hybrid' | 'openapi_only';

export interface DriveQrSessionStart {
  session_id: string;
  mode: DriveQrAuthMode;
  qrcode_url: string;
  qrcode_svg: string;
  qrcode_image?: string;
  expires_in: number;
}

export type DriveQrPollResult =
  | { status: 'waiting'; drive_auth?: DriveAuthStatus | null }
  | { status: 'scanned'; drive_auth?: DriveAuthStatus | null }
  | {
      status: 'confirmed';
      mode: DriveQrAuthMode;
      has_cookie: boolean;
      drive_auth?: DriveAuthStatus | null;
    }
  | {
      status: 'fallback_pkce';
      mode: 'openapi_only';
      qrcode_url: string;
      qrcode_svg: string;
      error?: string | null;
      drive_auth?: DriveAuthStatus | null;
    }
  | { status: 'expired'; drive_auth?: DriveAuthStatus | null }
  | { status: 'canceled'; drive_auth?: DriveAuthStatus | null };

export type Pan123AuthStatus = DriveAuthStatus;

async function postJsonEmpty<T>(url: string): Promise<T> {
  const res = await fetch(url, { method: 'POST' });
  if (!res.ok) {
    const body = await res.text();
    throw new ApiError(res.status, body);
  }
  return (await res.json()) as T;
}

export async function getDriveAuthStatus(driveId: string): Promise<DriveAuthStatus> {
  return fetchJson<DriveAuthStatus>(`/api/drives/${encodeURIComponent(driveId)}/auth`);
}

export async function testDriveAuth(driveId: string): Promise<DriveAuthStatus> {
  return postJsonEmpty<DriveAuthStatus>(`/api/drives/${encodeURIComponent(driveId)}/auth/test`);
}

export async function reauthorizeDriveAuth(driveId: string): Promise<DriveAuthStatus> {
  return postJsonEmpty<DriveAuthStatus>(
    `/api/drives/${encodeURIComponent(driveId)}/auth/reauthorize`,
  );
}

export async function clearDriveAuthCache(driveId: string): Promise<DriveAuthStatus> {
  return postJsonEmpty<DriveAuthStatus>(
    `/api/drives/${encodeURIComponent(driveId)}/auth/cache/clear`,
  );
}

export async function startDriveQrAuth(
  driveId: string,
  openapiOnly = false,
): Promise<DriveQrSessionStart> {
  const res = await fetch(`/api/drives/${encodeURIComponent(driveId)}/auth/qrcode`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ openapi_only: openapiOnly }),
  });
  if (!res.ok) {
    const body = await res.text();
    throw new ApiError(res.status, body);
  }
  return (await res.json()) as DriveQrSessionStart;
}

export async function pollDriveQrAuth(
  driveId: string,
  sessionId: string,
): Promise<DriveQrPollResult> {
  return fetchJson<DriveQrPollResult>(
    `/api/drives/${encodeURIComponent(driveId)}/auth/qrcode/${encodeURIComponent(sessionId)}`,
  );
}

// ── Integration Connectivity Tests ──

export type BuiltinIntegrationTestTarget = 'sources.telegram' | 'tmdb' | 'llm' | 'emby';

export type IntegrationTestTarget =
  | BuiltinIntegrationTestTarget
  | `site:${string}`
  | `notification:${string}`;

export type IntegrationProbeDetails =
  | {
      kind: 'pan1';
      uid: number;
    }
  | {
      kind: 'llm';
      model: string;
      listed_models_count?: number;
      model_listed?: boolean;
    }
  | {
      kind: 'emby';
      server_name?: string;
      version?: string;
      server_id?: string;
      notify_enabled: boolean;
    }
  | {
      kind: 'telegram';
      bot_id: number;
      username?: string;
      first_name: string;
    }
  | {
      kind: 'ntfy';
      server_url: string;
      topic: string;
      message_id?: string;
    };

export interface IntegrationCheckResult {
  target: IntegrationTestTarget;
  ok: boolean;
  checked_at: string;
  message: string;
  details: IntegrationProbeDetails | null;
  error: string | null;
}

export async function testIntegrationConnection(
  target: BuiltinIntegrationTestTarget,
): Promise<IntegrationCheckResult> {
  return postJsonEmpty<IntegrationCheckResult>(
    `/api/integrations/${encodeURIComponent(target)}/test`,
  );
}

export async function testSourceSiteConnection(siteId: string): Promise<IntegrationCheckResult> {
  return postJsonEmpty<IntegrationCheckResult>(
    `/api/sources/sites/${encodeURIComponent(siteId)}/test`,
  );
}

export async function testNotificationConnection(
  channelId: string,
): Promise<IntegrationCheckResult> {
  return postJsonEmpty<IntegrationCheckResult>(
    `/api/notifications/${encodeURIComponent(channelId)}/test`,
  );
}


