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
  priority: number;
  status: 'succeeded' | 'failed';
  scanned_files: number;
  upserted_files: number;
  pruned_files: number;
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
}

export interface Pan115ConfigView {
  request_interval_ms: number;
}

export interface Pan1ConfigView {
  base_url: string;
  cookie: SecretStatus;
  reply_message: string;
}

export interface TmdbConfigView {
  api_key: SecretStatus;
}

export interface OpenaiConfigView {
  api_key: SecretStatus;
  base_url: string;
  model: string;
}

export interface TelegramConfigView {
  bot_token: SecretStatus;
  user_id: number;
  api_url: string | null;
}

export interface LibraryConfigView {
  local_path: string;
}

export interface EmbyPathMapping {
  local_prefix: string;
  emby_prefix: string;
}

export interface EmbyConfigView {
  enable: boolean;
  server_url: string | null;
  api_key: SecretStatus;
  path_mapping: EmbyPathMapping;
}

export interface MediaServerConfigView {
  host: string;
  port: number;
  advertise_base_url: string | null;
  effective_advertise_base_url: string;
  strm_path_prefix: string;
}

export interface EmbyProxyConfigView {
  enable: boolean;
  host: string;
  port: number;
  upstream_base_url: string | null;
  api_key: SecretStatus;
}

export interface ConsoleConfigView {
  enable: boolean;
  host: string;
  port: number;
  readonly: boolean;
}

export interface ConfigSectionsView {
  drives: DriveConfigView[];
  pan115: Pan115ConfigView;
  pan1: Pan1ConfigView;
  tmdb: TmdbConfigView;
  openai: OpenaiConfigView;
  telegram: TelegramConfigView;
  library: LibraryConfigView;
  emby: EmbyConfigView;
  media_server: MediaServerConfigView;
  emby_proxy: EmbyProxyConfigView;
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
  | 'pan115'
  | 'pan1'
  | 'tmdb'
  | 'openai'
  | 'telegram'
  | 'library'
  | 'emby'
  | 'media_server'
  | 'emby_proxy';

export interface ConfigSectionUpdateMap {
  drives: {
    drives: DrivePatch[];
  };
  pan115: {
    request_interval_ms: number;
  };
  pan1: {
    base_url: string;
    cookie: SecretUpdate;
    reply_message: string;
  };
  tmdb: {
    api_key: SecretUpdate;
  };
  openai: {
    api_key: SecretUpdate;
    base_url: string;
    model: string;
  };
  telegram: {
    bot_token: SecretUpdate;
    user_id: number;
    api_url: string | null;
  };
  library: {
    local_path: string;
  };
  emby: {
    enable: boolean;
    server_url: string | null;
    api_key: SecretUpdate;
    path_mapping: EmbyPathMapping;
  };
  media_server: {
    host: string;
    port: number;
    advertise_base_url: string | null;
    strm_path_prefix: string;
  };
  emby_proxy: {
    enable: boolean;
    host: string;
    port: number;
    upstream_base_url: string | null;
    api_key: SecretUpdate;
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

export type IntegrationTestTarget = 'pan1' | 'tmdb' | 'openai' | 'emby' | 'telegram';

export type IntegrationProbeDetails =
  | {
      kind: 'pan1';
      uid: number;
    }
  | {
      kind: 'openai';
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
  target: IntegrationTestTarget,
): Promise<IntegrationCheckResult> {
  return postJsonEmpty<IntegrationCheckResult>(
    `/api/integrations/${encodeURIComponent(target)}/test`,
  );
}


