import type { ConfigResponse, EditableConfigSection } from './api';
import {
  computeDirtyDrives,
  driveDraftFromView,
  sortDrivesForDisplay,
  type DriveDraft,
} from './settings/driveDrafts';
import {
  computeDirtyNotifications,
  notificationDraftFromView,
  type NotificationDraft,
} from './settings/notificationDrafts';
import {
  UNCONFIGURED_SECRET,
  createSecretFieldState,
  isSecretFieldDirty,
  type SecretFieldState,
} from './settings/secrets';
import {
  dirtySectionsInGroup,
  SETTINGS_GROUPS,
  type DriveModalTarget,
  type SettingsGroupId,
} from './settings/settingsReadiness';
import {
  computeDirtySourceSites,
  sourceSiteDraftFromView,
  type SourceSiteDraft,
} from './settings/sourceSiteDrafts';

export * from './settings/secrets';
export * from './settings/embyWebhook';
export * from './settings/driveDrafts';
export * from './settings/sourceSiteDrafts';
export * from './settings/notificationDrafts';
export * from './settings/settingsErrors';
export * from './settings/settingsReadiness';

export interface SettingsDrafts {
  drives: DriveDraft[];
  sources_telegram: {
    enabled: boolean;
    bot_token: SecretFieldState;
    user_id: string;
    api_url: string;
  };
  sources_sites: SourceSiteDraft[];
  sources_parsers: {
    request_interval_ms: string;
  };
  notifications: NotificationDraft[];
  metadata: {
    tmdb_api_key: SecretFieldState;
    llm_api_key: SecretFieldState;
    llm_base_url: string;
    llm_model: string;
  };
  media_local: {
    local_path: string;
  };
  media_server: {
    host: string;
    port: string;
    advertise_base_url: string;
    strm_path_prefix: string;
  };
  media_emby: {
    server_url: string;
    api_key: SecretFieldState;
    notify_enable: boolean;
    local_prefix: string;
    emby_prefix: string;
    proxy_enable: boolean;
    proxy_host: string;
    proxy_port: string;
    webhook_enable: boolean;
    webhook_token: SecretFieldState;
  };
}

export type DraftKeyForSection<K extends EditableConfigSection> = K extends 'sources.telegram'
  ? 'sources_telegram'
  : K extends 'sources.sites'
    ? 'sources_sites'
    : K extends 'sources.parsers'
      ? 'sources_parsers'
      : K extends 'media.local'
        ? 'media_local'
        : K extends 'media.server'
          ? 'media_server'
          : K extends 'media.emby'
            ? 'media_emby'
            : K;

export function sectionToDraftKey<K extends EditableConfigSection>(
  section: K,
): DraftKeyForSection<K> {
  return section.replaceAll('.', '_') as DraftKeyForSection<K>;
}

export function createInitialDrafts(): SettingsDrafts {
  return {
    drives: [],
    sources_telegram: {
      enabled: false,
      bot_token: createSecretFieldState(UNCONFIGURED_SECRET),
      user_id: '0',
      api_url: '',
    },
    sources_sites: [],
    sources_parsers: {
      request_interval_ms: '1500',
    },
    notifications: [],
    metadata: {
      tmdb_api_key: createSecretFieldState(UNCONFIGURED_SECRET),
      llm_api_key: createSecretFieldState(UNCONFIGURED_SECRET),
      llm_base_url: '',
      llm_model: '',
    },
    media_local: {
      local_path: '',
    },
    media_server: {
      host: '0.0.0.0',
      port: '3100',
      advertise_base_url: '',
      strm_path_prefix: '/d',
    },
    media_emby: {
      server_url: '',
      api_key: createSecretFieldState(UNCONFIGURED_SECRET),
      notify_enable: false,
      local_prefix: '',
      emby_prefix: '',
      proxy_enable: false,
      proxy_host: '0.0.0.0',
      proxy_port: '8097',
      webhook_enable: false,
      webhook_token: createSecretFieldState(UNCONFIGURED_SECRET),
    },
  };
}

export function buildSectionDraft<K extends EditableConfigSection>(
  section: K,
  data: ConfigResponse,
): SettingsDrafts[DraftKeyForSection<K>] {
  const s = data.sections;
  switch (section) {
    case 'drives':
      return sortDrivesForDisplay(s.drives).map(
        driveDraftFromView,
      ) as SettingsDrafts[DraftKeyForSection<K>];
    case 'sources.telegram':
      return {
        enabled: s.sources.telegram.enabled,
        bot_token: createSecretFieldState(s.sources.telegram.bot_token),
        user_id: String(s.sources.telegram.user_id),
        api_url: s.sources.telegram.api_url ?? '',
      } as SettingsDrafts[DraftKeyForSection<K>];
    case 'sources.sites':
      return s.sources.sites.map(
        sourceSiteDraftFromView,
      ) as SettingsDrafts[DraftKeyForSection<K>];
    case 'sources.parsers':
      return {
        request_interval_ms: String(s.sources.parsers.pan115.request_interval_ms),
      } as SettingsDrafts[DraftKeyForSection<K>];
    case 'notifications':
      return s.notifications.map(
        notificationDraftFromView,
      ) as SettingsDrafts[DraftKeyForSection<K>];
    case 'metadata':
      return {
        tmdb_api_key: createSecretFieldState(s.metadata.tmdb.api_key),
        llm_api_key: createSecretFieldState(s.metadata.llm.api_key),
        llm_base_url: s.metadata.llm.base_url,
        llm_model: s.metadata.llm.model,
      } as SettingsDrafts[DraftKeyForSection<K>];
    case 'media.local':
      return {
        local_path: s.media.local_path,
      } as SettingsDrafts[DraftKeyForSection<K>];
    case 'media.server':
      return {
        host: s.media.server.host,
        port: String(s.media.server.port),
        advertise_base_url: s.media.server.advertise_base_url ?? '',
        strm_path_prefix: s.media.server.strm_path_prefix,
      } as SettingsDrafts[DraftKeyForSection<K>];
    case 'media.emby':
      return {
        server_url: s.media.emby.server_url ?? '',
        api_key: createSecretFieldState(s.media.emby.api_key),
        notify_enable: s.media.emby.notify.enable,
        local_prefix: s.media.emby.notify.path_mapping.local_prefix,
        emby_prefix: s.media.emby.notify.path_mapping.emby_prefix,
        proxy_enable: s.media.emby.proxy.enable,
        proxy_host: s.media.emby.proxy.host,
        proxy_port: String(s.media.emby.proxy.port),
        webhook_enable: s.media.emby.webhook.enable,
        webhook_token: createSecretFieldState(s.media.emby.webhook.token),
      } as SettingsDrafts[DraftKeyForSection<K>];
  }
}

export function buildAllDrafts(data: ConfigResponse): SettingsDrafts {
  return {
    drives: buildSectionDraft('drives', data),
    sources_telegram: buildSectionDraft('sources.telegram', data),
    sources_sites: buildSectionDraft('sources.sites', data),
    sources_parsers: buildSectionDraft('sources.parsers', data),
    notifications: buildSectionDraft('notifications', data),
    metadata: buildSectionDraft('metadata', data),
    media_local: buildSectionDraft('media.local', data),
    media_server: buildSectionDraft('media.server', data),
    media_emby: buildSectionDraft('media.emby', data),
  };
}

export type DirtySectionsMap = Record<EditableConfigSection, boolean>;

const CLEAN_DIRTY_SECTIONS: DirtySectionsMap = {
  drives: false,
  'sources.telegram': false,
  'sources.sites': false,
  'sources.parsers': false,
  notifications: false,
  metadata: false,
  'media.local': false,
  'media.server': false,
  'media.emby': false,
};

export function computeDirtySections(
  config: ConfigResponse | null,
  drafts: SettingsDrafts,
  createDriveDirty = false,
  createSiteDirty = false,
  createNotificationDirty = false,
): DirtySectionsMap {
  if (!config) {
    return { ...CLEAN_DIRTY_SECTIONS };
  }
  const s = config.sections;
  const trimStr = (val: string | number | null | undefined) => String(val ?? '').trim();
  const dirtyDrives = computeDirtyDrives(config, drafts.drives);
  const drivesDirty = createDriveDirty || Object.values(dirtyDrives).some(Boolean);
  const dirtySites = computeDirtySourceSites(config, drafts.sources_sites);
  const sitesDirty = createSiteDirty || Object.values(dirtySites).some(Boolean);
  const dirtyChannels = computeDirtyNotifications(config, drafts.notifications);
  const notificationsDirty = createNotificationDirty || Object.values(dirtyChannels).some(Boolean);

  return {
    drives: drivesDirty,
    'sources.telegram':
      drafts.sources_telegram.enabled !== s.sources.telegram.enabled ||
      trimStr(drafts.sources_telegram.user_id) !== String(s.sources.telegram.user_id) ||
      drafts.sources_telegram.api_url.trim() !== (s.sources.telegram.api_url ?? '') ||
      isSecretFieldDirty(drafts.sources_telegram.bot_token, true),
    'sources.sites': sitesDirty,
    'sources.parsers':
      trimStr(drafts.sources_parsers.request_interval_ms) !==
      String(s.sources.parsers.pan115.request_interval_ms),
    notifications: notificationsDirty,
    metadata:
      isSecretFieldDirty(drafts.metadata.tmdb_api_key, true) ||
      isSecretFieldDirty(drafts.metadata.llm_api_key, true) ||
      drafts.metadata.llm_base_url !== s.metadata.llm.base_url ||
      drafts.metadata.llm_model !== s.metadata.llm.model,
    'media.local': drafts.media_local.local_path !== s.media.local_path,
    'media.server':
      drafts.media_server.host !== s.media.server.host ||
      trimStr(drafts.media_server.port) !== String(s.media.server.port) ||
      drafts.media_server.advertise_base_url.trim() !== (s.media.server.advertise_base_url ?? '') ||
      drafts.media_server.strm_path_prefix !== s.media.server.strm_path_prefix,
    'media.emby':
      drafts.media_emby.server_url.trim() !== (s.media.emby.server_url ?? '') ||
      isSecretFieldDirty(drafts.media_emby.api_key, true) ||
      drafts.media_emby.notify_enable !== s.media.emby.notify.enable ||
      drafts.media_emby.local_prefix !== s.media.emby.notify.path_mapping.local_prefix ||
      drafts.media_emby.emby_prefix !== s.media.emby.notify.path_mapping.emby_prefix ||
      drafts.media_emby.proxy_enable !== s.media.emby.proxy.enable ||
      drafts.media_emby.proxy_host !== s.media.emby.proxy.host ||
      trimStr(drafts.media_emby.proxy_port) !== String(s.media.emby.proxy.port) ||
      drafts.media_emby.webhook_enable !== s.media.emby.webhook.enable ||
      isSecretFieldDirty(drafts.media_emby.webhook_token, true),
  };
}

export function hasAnyDirtySection(
  dirtyMap: Partial<Record<EditableConfigSection, boolean>>,
): boolean {
  return Object.values(dirtyMap).some(Boolean);
}

export {
  dirtySectionsInGroup,
  SETTINGS_GROUPS,
  type DriveModalTarget,
  type SettingsGroupId,
};
