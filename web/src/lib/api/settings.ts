import { fetchJson, jsonInit, postJsonEmpty, requestJson } from './client';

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

export interface EmbyWebhookConfigView {
  enable: boolean;
  token: SecretStatus;
}

export interface EmbyConfigView {
  server_url: string | null;
  api_key: SecretStatus;
  notify: EmbyNotifyConfigView;
  proxy: EmbyProxyConfigView;
  webhook: EmbyWebhookConfigView;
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
    webhook: {
      enable: boolean;
      token: SecretUpdate;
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
  return requestJson<ConfigResponse>(
    `/api/config/${encodeURIComponent(section)}`,
    jsonInit('PUT', payload),
  );
}

export async function listDrives(): Promise<DriveListResponse> {
  return fetchJson<DriveListResponse>('/api/drives');
}

export async function createDrive(payload: DrivePatch): Promise<ConfigResponse> {
  return requestJson<ConfigResponse>('/api/drives', jsonInit('POST', payload));
}

export async function updateDrive(driveId: string, payload: DrivePatch): Promise<ConfigResponse> {
  return requestJson<ConfigResponse>(
    `/api/drives/${encodeURIComponent(driveId)}`,
    jsonInit('PUT', payload),
  );
}

export async function deleteDrive(driveId: string): Promise<ConfigResponse> {
  return requestJson<ConfigResponse>(`/api/drives/${encodeURIComponent(driveId)}`, {
    method: 'DELETE',
  });
}

export async function reorderDrives(driveIds: string[]): Promise<ConfigResponse> {
  return requestJson<ConfigResponse>('/api/drives/reorder', jsonInit('PUT', { drive_ids: driveIds }));
}

// ── Source Sites & Notification Channels CRUD ──

export async function listSourceSites(): Promise<SourceSiteListResponse> {
  return fetchJson<SourceSiteListResponse>('/api/sources/sites');
}

export async function createSourceSite(payload: SourceSitePatch): Promise<ConfigResponse> {
  return requestJson<ConfigResponse>('/api/sources/sites', jsonInit('POST', payload));
}

export async function updateSourceSite(
  siteId: string,
  payload: SourceSitePatch,
): Promise<ConfigResponse> {
  return requestJson<ConfigResponse>(
    `/api/sources/sites/${encodeURIComponent(siteId)}`,
    jsonInit('PUT', payload),
  );
}

export async function deleteSourceSite(siteId: string): Promise<ConfigResponse> {
  return requestJson<ConfigResponse>(`/api/sources/sites/${encodeURIComponent(siteId)}`, {
    method: 'DELETE',
  });
}

export async function listNotifications(): Promise<NotificationListResponse> {
  return fetchJson<NotificationListResponse>('/api/notifications');
}

export async function createNotification(
  payload: NotificationChannelPatch,
): Promise<ConfigResponse> {
  return requestJson<ConfigResponse>('/api/notifications', jsonInit('POST', payload));
}

export async function updateNotification(
  channelId: string,
  payload: NotificationChannelPatch,
): Promise<ConfigResponse> {
  return requestJson<ConfigResponse>(
    `/api/notifications/${encodeURIComponent(channelId)}`,
    jsonInit('PUT', payload),
  );
}

export async function deleteNotification(channelId: string): Promise<ConfigResponse> {
  return requestJson<ConfigResponse>(`/api/notifications/${encodeURIComponent(channelId)}`, {
    method: 'DELETE',
  });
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
