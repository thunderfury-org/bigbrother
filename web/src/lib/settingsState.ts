import type { ConfigResponse, EditableConfigSection } from './api';
import {
  computeDirtyDrives,
  driveDraftFromView,
  sortDrivesForDisplay,
  type DriveDraft,
} from './settings/driveDrafts';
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

export * from './settings/secrets';
export * from './settings/driveDrafts';
export * from './settings/settingsErrors';
export * from './settings/settingsReadiness';

export interface SettingsDrafts {
  drives: DriveDraft[];
  pan1: {
    base_url: string;
    cookie: SecretFieldState;
    reply_message: string;
  };
  pan115: {
    request_interval_ms: string;
  };
  library: {
    local_path: string;
  };
  media_server: {
    host: string;
    port: string;
    advertise_base_url: string;
    strm_path_prefix: string;
  };
  tmdb: {
    api_key: SecretFieldState;
  };
  openai: {
    api_key: SecretFieldState;
    base_url: string;
    model: string;
  };
  telegram: {
    bot_token: SecretFieldState;
    user_id: string;
    api_url: string;
  };
  emby: {
    enable: boolean;
    server_url: string;
    api_key: SecretFieldState;
    local_prefix: string;
    emby_prefix: string;
  };
  emby_proxy: {
    enable: boolean;
    host: string;
    port: string;
    upstream_base_url: string;
    api_key: SecretFieldState;
  };
}

export function createInitialDrafts(): SettingsDrafts {
  return {
    drives: [],
    pan1: {
      base_url: 'https://123panfx.com',
      cookie: createSecretFieldState(UNCONFIGURED_SECRET),
      reply_message: '',
    },
    pan115: {
      request_interval_ms: '1500',
    },
    library: {
      local_path: '',
    },
    media_server: {
      host: '0.0.0.0',
      port: '3100',
      advertise_base_url: '',
      strm_path_prefix: '/d',
    },
    tmdb: {
      api_key: createSecretFieldState(UNCONFIGURED_SECRET),
    },
    openai: {
      api_key: createSecretFieldState(UNCONFIGURED_SECRET),
      base_url: '',
      model: '',
    },
    telegram: {
      bot_token: createSecretFieldState(UNCONFIGURED_SECRET),
      user_id: '0',
      api_url: '',
    },
    emby: {
      enable: false,
      server_url: '',
      api_key: createSecretFieldState(UNCONFIGURED_SECRET),
      local_prefix: '',
      emby_prefix: '',
    },
    emby_proxy: {
      enable: false,
      host: '0.0.0.0',
      port: '8097',
      upstream_base_url: '',
      api_key: createSecretFieldState(UNCONFIGURED_SECRET),
    },
  };
}

export function buildSectionDraft<K extends EditableConfigSection>(
  section: K,
  data: ConfigResponse,
): SettingsDrafts[K] {
  const s = data.sections;
  switch (section) {
    case 'drives':
      return sortDrivesForDisplay(s.drives).map(driveDraftFromView) as SettingsDrafts[K];
    case 'pan1':
      return {
        base_url: s.pan1.base_url,
        cookie: createSecretFieldState(s.pan1.cookie),
        reply_message: s.pan1.reply_message,
      } as SettingsDrafts[K];
    case 'pan115':
      return {
        request_interval_ms: String(s.pan115.request_interval_ms),
      } as SettingsDrafts[K];
    case 'library':
      return {
        local_path: s.library.local_path,
      } as SettingsDrafts[K];
    case 'media_server':
      return {
        host: s.media_server.host,
        port: String(s.media_server.port),
        advertise_base_url: s.media_server.advertise_base_url ?? '',
        strm_path_prefix: s.media_server.strm_path_prefix,
      } as SettingsDrafts[K];
    case 'tmdb':
      return {
        api_key: createSecretFieldState(s.tmdb.api_key),
      } as SettingsDrafts[K];
    case 'openai':
      return {
        api_key: createSecretFieldState(s.openai.api_key),
        base_url: s.openai.base_url,
        model: s.openai.model,
      } as SettingsDrafts[K];
    case 'telegram':
      return {
        bot_token: createSecretFieldState(s.telegram.bot_token),
        user_id: String(s.telegram.user_id),
        api_url: s.telegram.api_url ?? '',
      } as SettingsDrafts[K];
    case 'emby':
      return {
        enable: s.emby.enable,
        server_url: s.emby.server_url ?? '',
        api_key: createSecretFieldState(s.emby.api_key),
        local_prefix: s.emby.path_mapping.local_prefix,
        emby_prefix: s.emby.path_mapping.emby_prefix,
      } as SettingsDrafts[K];
    case 'emby_proxy':
      return {
        enable: s.emby_proxy.enable,
        host: s.emby_proxy.host,
        port: String(s.emby_proxy.port),
        upstream_base_url: s.emby_proxy.upstream_base_url ?? '',
        api_key: createSecretFieldState(s.emby_proxy.api_key),
      } as SettingsDrafts[K];
  }
}

export function buildAllDrafts(data: ConfigResponse): SettingsDrafts {
  return {
    drives: buildSectionDraft('drives', data),
    pan1: buildSectionDraft('pan1', data),
    pan115: buildSectionDraft('pan115', data),
    library: buildSectionDraft('library', data),
    media_server: buildSectionDraft('media_server', data),
    tmdb: buildSectionDraft('tmdb', data),
    openai: buildSectionDraft('openai', data),
    telegram: buildSectionDraft('telegram', data),
    emby: buildSectionDraft('emby', data),
    emby_proxy: buildSectionDraft('emby_proxy', data),
  };
}

export type DirtySectionsMap = Record<EditableConfigSection, boolean>;

const CLEAN_DIRTY_SECTIONS: DirtySectionsMap = {
  drives: false,
  pan1: false,
  pan115: false,
  library: false,
  media_server: false,
  tmdb: false,
  openai: false,
  telegram: false,
  emby: false,
  emby_proxy: false,
};

export function computeDirtySections(
  config: ConfigResponse | null,
  drafts: SettingsDrafts,
  createDriveDirty = false,
): DirtySectionsMap {
  if (!config) {
    return { ...CLEAN_DIRTY_SECTIONS };
  }
  const s = config.sections;
  const trimStr = (val: string | number | null | undefined) => String(val ?? '').trim();
  const dirtyDrives = computeDirtyDrives(config, drafts.drives);
  const drivesDirty = createDriveDirty || Object.values(dirtyDrives).some(Boolean);

  return {
    drives: drivesDirty,
    pan1:
      drafts.pan1.base_url !== s.pan1.base_url ||
      drafts.pan1.reply_message !== s.pan1.reply_message ||
      isSecretFieldDirty(drafts.pan1.cookie, true),
    pan115: trimStr(drafts.pan115.request_interval_ms) !== String(s.pan115.request_interval_ms),
    library: drafts.library.local_path !== s.library.local_path,
    media_server:
      drafts.media_server.host !== s.media_server.host ||
      trimStr(drafts.media_server.port) !== String(s.media_server.port) ||
      drafts.media_server.advertise_base_url.trim() !== (s.media_server.advertise_base_url ?? '') ||
      drafts.media_server.strm_path_prefix !== s.media_server.strm_path_prefix,
    tmdb: isSecretFieldDirty(drafts.tmdb.api_key, true),
    openai:
      drafts.openai.base_url !== s.openai.base_url ||
      drafts.openai.model !== s.openai.model ||
      isSecretFieldDirty(drafts.openai.api_key, true),
    telegram:
      trimStr(drafts.telegram.user_id) !== String(s.telegram.user_id) ||
      drafts.telegram.api_url.trim() !== (s.telegram.api_url ?? '') ||
      isSecretFieldDirty(drafts.telegram.bot_token, true),
    emby:
      drafts.emby.enable !== s.emby.enable ||
      drafts.emby.server_url.trim() !== (s.emby.server_url ?? '') ||
      drafts.emby.local_prefix !== s.emby.path_mapping.local_prefix ||
      drafts.emby.emby_prefix !== s.emby.path_mapping.emby_prefix ||
      isSecretFieldDirty(drafts.emby.api_key, true),
    emby_proxy:
      drafts.emby_proxy.enable !== s.emby_proxy.enable ||
      drafts.emby_proxy.host !== s.emby_proxy.host ||
      trimStr(drafts.emby_proxy.port) !== String(s.emby_proxy.port) ||
      drafts.emby_proxy.upstream_base_url.trim() !== (s.emby_proxy.upstream_base_url ?? '') ||
      isSecretFieldDirty(drafts.emby_proxy.api_key, true),
  };
}

export function hasAnyDirtySection(
  dirtyMap: Partial<Record<EditableConfigSection, boolean>>,
): boolean {
  return Object.values(dirtyMap).some(Boolean);
}

// Keep SETTINGS_GROUPS and SettingsGroupId imported cleanly for re-export checks
export {
  dirtySectionsInGroup,
  SETTINGS_GROUPS,
  type DriveModalTarget,
  type SettingsGroupId,
};
