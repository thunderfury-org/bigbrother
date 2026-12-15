import {
  ApiError,
  type ConfigResponse,
  type DriveAuthActionKind,
  type DriveAuthorizationState,
  type DriveAuthStatus,
  type DriveConfigView,
  type DrivePatch,
  type DriveProviderKind,
  type EditableConfigSection,
  type IntegrationCheckResult,
  type IntegrationProbeDetails,
  type IntegrationTestTarget,
  type SecretStatus,
  type SecretUpdate,
} from './api';

export type SecretKind = 'password' | 'secret';
export type SettingsGroupId = 'drives' | 'library' | 'messaging' | 'playback';
export type SettingsTabId = SettingsGroupId;
export type ConfigSectionName = EditableConfigSection | 'console';
export type SectionReloadKind = 'live' | 'restart' | 'readonly';

export const DEFAULT_AUTH_SERVER_BASE_URL = 'https://api.oplist.org';

export interface SettingsGroupMeta {
  id: SettingsGroupId;
  label: string;
  sublabel: string;
  description: string;
  sections: readonly ConfigSectionName[];
}

export const SETTINGS_GROUPS: readonly SettingsGroupMeta[] = [
  {
    id: 'drives',
    label: '网盘与来源',
    sublabel: '123 云盘、115、夸克、分享社区',
    description: '管理多网盘媒体库与优先级、分享社区及公开链接解析',
    sections: ['drives', 'pan1', 'pan115'],
  },
  {
    id: 'library',
    label: '媒体库与识别',
    sublabel: '路径、TMDB、OpenAI',
    description: '配置本地 STRM 根目录以及影片元数据解析',
    sections: ['library', 'tmdb', 'openai'],
  },
  {
    id: 'messaging',
    label: '消息与推送',
    sublabel: 'Telegram 机器人',
    description: '配置 Telegram 机器人接收来源与推送导入结果',
    sections: ['telegram'],
  },
  {
    id: 'playback',
    label: 'Emby 与本地服务',
    sublabel: 'STRM、通知、代理、控制台',
    description: '配置 STRM 重定向服务、Emby 联动与本机控制台信息',
    sections: ['media_server', 'emby', 'emby_proxy', 'console'],
  },
];

const VALID_GROUPS = new Set<SettingsGroupId>(SETTINGS_GROUPS.map((g) => g.id));

export function parseSettingsGroupParam(raw: string | null | undefined): SettingsGroupId {
  if (raw && VALID_GROUPS.has(raw as SettingsGroupId)) {
    return raw as SettingsGroupId;
  }
  return 'drives';
}

export interface SectionReloadBadge {
  kind: SectionReloadKind;
  label: string;
}

const HOT_RELOAD_SECTIONS: ReadonlySet<ConfigSectionName> = new Set<ConfigSectionName>([
  'drives',
  'pan115',
  'pan1',
  'tmdb',
  'openai',
  'telegram',
  'emby',
  'library',
]);

export function driveProviderLabel(provider: DriveProviderKind): string {
  switch (provider) {
    case 'pan123':
      return '123 云盘';
    case 'pan115':
      return '115 网盘';
    case 'quark':
      return '夸克网盘';
  }
}

export function sortDrivesForDisplay<T extends { priority: number }>(drives: readonly T[]): T[] {
  return drives
    .map((drive, index) => ({ drive, index }))
    .sort((a, b) => b.drive.priority - a.drive.priority || a.index - b.index)
    .map((entry) => entry.drive);
}

export function moveDriveOrder(
  orderedIds: readonly string[],
  index: number,
  direction: 'up' | 'down',
): string[] | null {
  const target = direction === 'up' ? index - 1 : index + 1;
  if (index < 0 || index >= orderedIds.length || target < 0 || target >= orderedIds.length) {
    return null;
  }
  const next = [...orderedIds];
  const [moved] = next.splice(index, 1);
  next.splice(target, 0, moved);
  return next;
}

export function suggestDriveId(
  provider: DriveProviderKind,
  existingIds: readonly string[],
): string {
  const taken = new Set(existingIds.map((id) => id.trim()));
  const base = `${provider}-main`;
  if (!taken.has(base)) {
    return base;
  }
  let suffix = 2;
  while (taken.has(`${provider}-${suffix}`)) {
    suffix += 1;
  }
  return `${provider}-${suffix}`;
}

export function suggestDriveName(
  provider: DriveProviderKind,
  existingDrives: readonly { provider: DriveProviderKind }[],
): string {
  const base = driveProviderLabel(provider);
  const count = existingDrives.filter((d) => d.provider === provider).length;
  return count === 0 ? base : `${base} ${count + 1}`;
}

export function suggestNextDrivePriority(existingDrives: readonly { priority: number }[]): number {
  if (existingDrives.length === 0) {
    return 100;
  }
  const minPriority = Math.min(...existingDrives.map((d) => d.priority));
  if (minPriority > 100) {
    return minPriority - 100;
  }
  if (minPriority > 10) {
    return minPriority - 10;
  }
  return minPriority - 1;
}

export function validateNewDriveId(
  rawId: string,
  existingIds: readonly string[],
): string | null {
  const id = rawId.trim();
  if (!id) {
    return '网盘 ID 不能为空';
  }
  if (id.length > 64 || !/^[A-Za-z0-9_-]+$/.test(id)) {
    return '网盘 ID 须为 1..=64 位字母、数字、下划线或连字符';
  }
  if (id === 'reorder') {
    return '网盘 ID 不能为保留字 reorder';
  }
  if (existingIds.includes(id)) {
    return `网盘 ID "${id}" 已存在`;
  }
  return null;
}

export interface SecretFieldState {
  status: SecretStatus;
  input: string;
  pendingClear: boolean;
}

export function createSecretFieldState(status: SecretStatus): SecretFieldState {
  return {
    status,
    input: '',
    pendingClear: false,
  };
}

export function setSecretInput(state: SecretFieldState, value: string): SecretFieldState {
  return {
    ...state,
    input: value,
    pendingClear: value.length > 0 ? false : state.pendingClear,
  };
}

export function markSecretClear(state: SecretFieldState): SecretFieldState {
  return {
    ...state,
    input: '',
    pendingClear: true,
  };
}

export function cancelSecretClear(state: SecretFieldState): SecretFieldState {
  return {
    ...state,
    pendingClear: false,
  };
}

export function isSecretFieldDirty(state: SecretFieldState, trimValue = true): boolean {
  if (state.pendingClear) return true;
  return trimValue ? state.input.trim().length > 0 : state.input.length > 0;
}

export function toSecretUpdate(state: SecretFieldState, trimValue = true): SecretUpdate {
  if (state.pendingClear) {
    return { action: 'clear' };
  }
  const value = trimValue ? state.input.trim() : state.input;
  if (value.length > 0) {
    return { action: 'set', value };
  }
  return { action: 'keep' };
}

export function secretPlaceholder(state: SecretFieldState, kind: SecretKind = 'secret'): string {
  if (state.pendingClear) {
    return '保存后将清空当前值';
  }
  if (state.input.length > 0) {
    return '已输入新值';
  }
  if (state.status.configured) {
    return kind === 'password' ? '已配置密码，留空保持不变' : '已配置，留空保持不变';
  }
  return '输入新值，留空保持不变';
}

export function secretStatusSummary(state: SecretFieldState, kind: SecretKind = 'secret'): string {
  if (state.pendingClear) {
    return '待清除';
  }
  if (state.input.length > 0) {
    return '待更新';
  }
  if (state.status.configured) {
    if (kind === 'password') {
      return '已配置';
    }
    return state.status.preview ? `已配置 ${state.status.preview}` : '已配置';
  }
  return '未配置';
}

export interface SecretStatusBadgeParts {
  tone: 'clear' | 'pending' | 'configured' | 'empty';
  label: string;
  preview: string | null;
}

export function secretStatusBadgeParts(
  state: SecretFieldState,
  kind: SecretKind = 'secret',
): SecretStatusBadgeParts {
  if (state.pendingClear) {
    return { tone: 'clear', label: '待清除', preview: null };
  }
  if (state.input.length > 0) {
    return { tone: 'pending', label: '待更新', preview: null };
  }
  if (state.status.configured) {
    return {
      tone: 'configured',
      label: '已配置',
      preview: kind === 'password' ? null : state.status.preview,
    };
  }
  return { tone: 'empty', label: '未配置', preview: null };
}

export interface DriveDraft {
  drive_id: string;
  exists: boolean;
  provider: DriveProviderKind;
  name: string;
  enabled: boolean;
  priority: string;
  remote_path: string;
  username: string;
  password: SecretFieldState;
  auth_server_base_url: string;
  client_id: string;
  refresh_token: SecretFieldState;
  cookie: SecretFieldState;
}

const UNCONFIGURED_SECRET: SecretStatus = { configured: false, preview: null };

export function driveDraftFromView(drive: DriveConfigView): DriveDraft {
  const base = {
    drive_id: drive.id,
    exists: true,
    provider: drive.provider,
    name: drive.name,
    enabled: drive.enabled,
    priority: String(drive.priority),
    remote_path: drive.remote_path,
  };
  switch (drive.provider) {
    case 'pan123':
      return {
        ...base,
        username: drive.username,
        password: createSecretFieldState(drive.password),
        auth_server_base_url: drive.auth_server_base_url,
        client_id: '',
        refresh_token: createSecretFieldState(UNCONFIGURED_SECRET),
        cookie: createSecretFieldState(UNCONFIGURED_SECRET),
      };
    case 'pan115':
      return {
        ...base,
        username: '',
        password: createSecretFieldState(UNCONFIGURED_SECRET),
        auth_server_base_url: drive.auth_server_base_url,
        client_id: drive.client_id,
        refresh_token: createSecretFieldState(drive.refresh_token),
        cookie: createSecretFieldState(UNCONFIGURED_SECRET),
      };
    case 'quark':
      return {
        ...base,
        username: '',
        password: createSecretFieldState(UNCONFIGURED_SECRET),
        auth_server_base_url: DEFAULT_AUTH_SERVER_BASE_URL,
        client_id: '',
        refresh_token: createSecretFieldState(UNCONFIGURED_SECRET),
        cookie: createSecretFieldState(drive.cookie),
      };
  }
}

export function createEmptyDriveDraft(
  provider: DriveProviderKind,
  existingDrives: readonly { id: string; provider: DriveProviderKind; priority: number }[],
): DriveDraft {
  return {
    drive_id: suggestDriveId(
      provider,
      existingDrives.map((d) => d.id),
    ),
    exists: false,
    provider,
    name: suggestDriveName(provider, existingDrives),
    enabled: true,
    priority: String(suggestNextDrivePriority(existingDrives)),
    remote_path: '',
    username: '',
    password: createSecretFieldState(UNCONFIGURED_SECRET),
    auth_server_base_url: DEFAULT_AUTH_SERVER_BASE_URL,
    client_id: '',
    refresh_token: createSecretFieldState(UNCONFIGURED_SECRET),
    cookie: createSecretFieldState(UNCONFIGURED_SECRET),
  };
}

export function isCreateDriveDraftDirty(draft: DriveDraft): boolean {
  return (
    draft.remote_path.trim().length > 0 ||
    draft.username.trim().length > 0 ||
    draft.client_id.trim().length > 0 ||
    isSecretFieldDirty(draft.password, false) ||
    isSecretFieldDirty(draft.refresh_token, true) ||
    isSecretFieldDirty(draft.cookie, true)
  );
}

export function buildDrivePatchFromDraft(
  draft: DriveDraft,
  includeId: boolean,
  parsedPriority?: number,
): DrivePatch {
  const priorityTrimmed = String(draft.priority).trim();
  const priority =
    parsedPriority ?? (/^-?\d+$/.test(priorityTrimmed) ? Number(priorityTrimmed) : 100);
  const base: DrivePatch = {
    ...(includeId ? { id: draft.drive_id.trim() } : {}),
    name: draft.name,
    provider: draft.provider,
    enabled: draft.enabled,
    priority,
    remote_path: draft.remote_path,
  };

  switch (draft.provider) {
    case 'pan123':
      return {
        ...base,
        username: draft.username,
        password: toSecretUpdate(draft.password, false),
        auth_server_base_url: draft.auth_server_base_url,
      };
    case 'pan115':
      return {
        ...base,
        auth_server_base_url: draft.auth_server_base_url,
        client_id: draft.client_id,
        refresh_token: toSecretUpdate(draft.refresh_token, true),
      };
    case 'quark':
      return {
        ...base,
        cookie: toSecretUpdate(draft.cookie, true),
      };
  }
}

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

export function isDriveDraftDirty(drive: DriveConfigView, draft: DriveDraft): boolean {
  const trimStr = (val: string | number | null | undefined) => String(val ?? '').trim();
  if (
    draft.name !== drive.name ||
    draft.enabled !== drive.enabled ||
    trimStr(draft.priority) !== String(drive.priority) ||
    draft.remote_path !== drive.remote_path
  ) {
    return true;
  }
  switch (drive.provider) {
    case 'pan123':
      return (
        draft.username !== drive.username ||
        draft.auth_server_base_url !== drive.auth_server_base_url ||
        isSecretFieldDirty(draft.password, false)
      );
    case 'pan115':
      return (
        draft.auth_server_base_url !== drive.auth_server_base_url ||
        draft.client_id !== drive.client_id ||
        isSecretFieldDirty(draft.refresh_token, true)
      );
    case 'quark':
      return isSecretFieldDirty(draft.cookie, true);
  }
}

export function computeDirtyDrives(
  config: ConfigResponse | null,
  driveDrafts: readonly DriveDraft[],
): Record<string, boolean> {
  if (!config) return {};
  const byId = new Map(config.sections.drives.map((d) => [d.id, d]));
  const result: Record<string, boolean> = {};
  for (const draft of driveDrafts) {
    const serverDrive = byId.get(draft.drive_id);
    result[draft.drive_id] = serverDrive ? isDriveDraftDirty(serverDrive, draft) : true;
  }
  return result;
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

export function dirtySectionsInGroup(
  groupId: SettingsGroupId,
  dirtyMap: Partial<Record<EditableConfigSection, boolean>>,
): EditableConfigSection[] {
  const group = SETTINGS_GROUPS.find((g) => g.id === groupId);
  if (!group) return [];
  return group.sections.filter(
    (sec): sec is EditableConfigSection => sec !== 'console' && Boolean(dirtyMap[sec]),
  );
}

export interface ParsedConfigError {
  summary: string;
  fieldErrors: Record<string, string>;
}

export function parseConfigApiError(err: unknown): ParsedConfigError {
  if (!(err instanceof ApiError)) {
    return {
      summary: err instanceof Error ? err.message : String(err),
      fieldErrors: {},
    };
  }

  try {
    const parsed = JSON.parse(err.body) as {
      error?: unknown;
      errors?: unknown;
    };
    const fieldErrors: Record<string, string> = {};
    if (Array.isArray(parsed.errors)) {
      for (const item of parsed.errors) {
        if (
          item &&
          typeof item === 'object' &&
          'field' in item &&
          'message' in item &&
          typeof item.field === 'string' &&
          typeof item.message === 'string'
        ) {
          fieldErrors[item.field] = fieldErrors[item.field]
            ? `${fieldErrors[item.field]}；${item.message}`
            : item.message;
        }
      }
    }
    const summary =
      typeof parsed.error === 'string' && parsed.error.trim().length > 0
        ? parsed.error
        : err.body || `HTTP ${err.status}`;
    return { summary, fieldErrors };
  } catch {
    return {
      summary: err.body || `HTTP ${err.status}`,
      fieldErrors: {},
    };
  }
}

export function pendingRestartLabel(section: string): string {
  switch (section) {
    case 'media_server':
      return 'Media Server';
    case 'emby_proxy':
      return 'Emby 播放代理';
    case 'console':
      return 'Web 控制台';
    default:
      return section;
  }
}

export function sectionGroupId(section: string): SettingsGroupId | null {
  switch (section) {
    case 'drives':
    case 'pan1':
    case 'pan115':
      return 'drives';
    case 'library':
    case 'tmdb':
    case 'openai':
      return 'library';
    case 'telegram':
      return 'messaging';
    case 'media_server':
    case 'emby':
    case 'emby_proxy':
    case 'console':
      return 'playback';
    default:
      return null;
  }
}

export const sectionTabId = sectionGroupId;

export function isHotReloadSection(section: ConfigSectionName): boolean {
  return HOT_RELOAD_SECTIONS.has(section);
}

export function sectionReloadBadge(
  section: ConfigSectionName,
  pendingRestartSections: readonly string[],
): SectionReloadBadge {
  if (section === 'console') {
    return { kind: 'readonly', label: '只读，需改配置文件重启' };
  }
  if (isHotReloadSection(section)) {
    return { kind: 'live', label: '即时生效' };
  }
  return {
    kind: 'restart',
    label: pendingRestartSections.includes(section) ? '待重启生效' : '需重启生效',
  };
}

export interface SectionSaveToast {
  kind: 'success' | 'warning';
  message: string;
}

export function saveSectionToast(
  section: EditableConfigSection,
  label: string,
  pendingRestartSections: readonly string[],
): SectionSaveToast {
  if (pendingRestartSections.includes(section)) {
    return {
      kind: 'warning',
      message: `已保存「${label}」配置，需重启 BigBrother 服务后生效`,
    };
  }
  if (isHotReloadSection(section)) {
    return {
      kind: 'success',
      message: `已保存「${label}」配置，已立即生效`,
    };
  }
  return {
    kind: 'success',
    message: `已保存「${label}」配置`,
  };
}

export type DriveAuthTone = 'muted' | 'warn' | 'ok' | 'danger';

export interface DriveAuthStatusMeta {
  label: string;
  tone: DriveAuthTone;
}

export function driveAuthStatusMeta(status: DriveAuthorizationState): DriveAuthStatusMeta {
  switch (status) {
    case 'unconfigured':
      return { label: '未配置', tone: 'muted' };
    case 'unauthorized':
      return { label: '未授权', tone: 'warn' };
    case 'authorized':
      return { label: '已授权', tone: 'ok' };
    case 'expired':
      return { label: '已过期', tone: 'danger' };
  }
}

export function driveAuthActionLabel(action: DriveAuthActionKind): string {
  return action === 'test' ? '测试连接' : '重新授权';
}

export function driveAuthNeedsAttention(auth: DriveAuthStatus | null): boolean {
  return auth !== null && (auth.status === 'unauthorized' || auth.status === 'expired');
}

export interface DriveAuthSlot {
  loading: boolean;
  status: DriveAuthStatus | null;
  error: string;
  unsupported: boolean;
  busyAction: 'test' | 'reauthorize' | 'clear' | null;
}

export type DriveAuthMap = Record<string, DriveAuthSlot>;

export function hasDriveCredentialsConfigured(drive: DriveConfigView): boolean {
  switch (drive.provider) {
    case 'pan123':
      return drive.username.trim().length > 0 && drive.password.configured;
    case 'pan115':
      return drive.client_id.trim().length > 0 && drive.refresh_token.configured;
    case 'quark':
      return drive.cookie.configured;
  }
}

export interface DriveAuthBannerInfo {
  tone: 'warn' | 'danger';
  title: string;
  detail: string;
}

export function driveAuthSummaryBanner(
  drives: readonly DriveConfigView[],
  authMap: DriveAuthMap,
): DriveAuthBannerInfo | null {
  const enabled = sortDrivesForDisplay(drives).filter((d) => d.enabled);
  const expired = enabled.filter((d) => authMap[d.id]?.status?.status === 'expired');
  if (expired.length > 0) {
    const names = expired.map((d) => d.name || d.id).join('、');
    return {
      tone: 'danger',
      title: `${expired.length} 个网盘访问令牌已过期：${names}`,
      detail: '请前往对应网盘卡片点击「测试连接」尝试自动续期，或点击「重新授权」刷新令牌。',
    };
  }
  const unauthorized = enabled.filter((d) => authMap[d.id]?.status?.status === 'unauthorized');
  if (unauthorized.length > 0) {
    const names = unauthorized.map((d) => d.name || d.id).join('、');
    return {
      tone: 'warn',
      title: `${unauthorized.length} 个网盘尚未完成授权：${names}`,
      detail: '凭据已保存，但当前未持有有效访问令牌。请前往对应网盘卡片完成连接测试或授权。',
    };
  }
  return null;
}

export type ReadinessTone = 'ok' | 'warn' | 'danger' | 'muted' | 'optional';

export interface ReadinessItem {
  id: 'drives' | 'library' | 'tmdb' | 'telegram';
  label: string;
  statusLabel: string;
  tone: ReadinessTone;
  required: boolean;
  group: SettingsGroupId;
  anchorId: string;
}

export function computeReadinessItems(
  config: ConfigResponse,
  driveAuthMap: DriveAuthMap,
): ReadinessItem[] {
  const drives = config.sections.drives;
  const enabledDrives = drives.filter((d) => d.enabled);

  let drivesTone: ReadinessTone = 'muted';
  let drivesStatus = '待配置';

  if (drives.length === 0) {
    drivesTone = 'muted';
    drivesStatus = '待配置';
  } else if (enabledDrives.length === 0) {
    drivesTone = 'muted';
    drivesStatus = '未启用';
  } else {
    let expiredCount = 0;
    let unauthorizedCount = 0;
    let readyCount = 0;
    let unconfiguredCount = 0;

    for (const drive of enabledDrives) {
      const slot = driveAuthMap[drive.id];
      const authStatus = slot?.status?.status;
      if (authStatus === 'expired') {
        expiredCount += 1;
      } else if (authStatus === 'unauthorized') {
        unauthorizedCount += 1;
      } else if (authStatus === 'authorized') {
        readyCount += 1;
      // Interim ADR-0006 (#221/#222): when pan115/quark lack live DriveAuthSession probes, fall back to saved credential check.
      } else if (authStatus === 'unconfigured') {
        unconfiguredCount += 1;
      } else if (hasDriveCredentialsConfigured(drive)) {
        readyCount += 1;
      } else {
        unconfiguredCount += 1;
      }
    }

    if (expiredCount > 0) {
      drivesTone = 'danger';
      drivesStatus = `${expiredCount} 个已过期`;
    } else if (unauthorizedCount > 0) {
      drivesTone = 'warn';
      drivesStatus = `${unauthorizedCount} 个待授权`;
    } else if (unconfiguredCount > 0) {
      drivesTone = readyCount > 0 ? 'warn' : 'muted';
      drivesStatus =
        readyCount > 0 ? `${readyCount}/${enabledDrives.length} 已就绪` : '待配置';
    } else if (enabledDrives.length === 1) {
      const onlySlot = driveAuthMap[enabledDrives[0].id];
      drivesTone = 'ok';
      drivesStatus = onlySlot?.status?.status === 'authorized' ? '已授权' : '已就绪';
    } else {
      drivesTone = 'ok';
      drivesStatus = `${enabledDrives.length} 个已就绪`;
    }
  }

  const libraryReady = config.sections.library.local_path.trim().length > 0;
  const tmdbReady = config.sections.tmdb.api_key.configured;
  const telegramReady = config.sections.telegram.bot_token.configured;

  return [
    {
      id: 'drives',
      label: '媒体网盘',
      statusLabel: drivesStatus,
      tone: drivesTone,
      required: true,
      group: 'drives',
      anchorId: 'section-drives',
    },
    {
      id: 'library',
      label: '媒体库路径',
      statusLabel: libraryReady ? '已配置' : '待配置',
      tone: libraryReady ? 'ok' : 'muted',
      required: true,
      group: 'library',
      anchorId: 'section-library',
    },
    {
      id: 'tmdb',
      label: 'TMDB',
      statusLabel: tmdbReady ? '已配置' : '待配置',
      tone: tmdbReady ? 'ok' : 'muted',
      required: true,
      group: 'library',
      anchorId: 'section-tmdb',
    },
    {
      id: 'telegram',
      label: 'Telegram',
      statusLabel: telegramReady ? '已配置' : '未启用',
      tone: telegramReady ? 'ok' : 'optional',
      required: false,
      group: 'messaging',
      anchorId: 'section-telegram',
    },
  ];
}

export interface GroupIndicator {
  tone: 'danger' | 'dirty' | 'warn' | 'ok';
  title: string;
}

export function computeGroupIndicator(
  groupId: SettingsGroupId,
  config: ConfigResponse | null,
  driveAuthMap: DriveAuthMap,
  dirtyMap: Partial<Record<EditableConfigSection, boolean>>,
): GroupIndicator | null {
  const enabledDrives = config ? config.sections.drives.filter((d) => d.enabled) : [];
  if (
    groupId === 'drives' &&
    enabledDrives.some((d) => driveAuthMap[d.id]?.status?.status === 'expired')
  ) {
    return { tone: 'danger', title: '存在网盘令牌已过期' };
  }
  if (dirtySectionsInGroup(groupId, dirtyMap).length > 0) {
    return { tone: 'dirty', title: '存在未保存更改' };
  }
  if (
    groupId === 'drives' &&
    enabledDrives.some((d) => driveAuthMap[d.id]?.status?.status === 'unauthorized')
  ) {
    return { tone: 'warn', title: '存在网盘尚未授权' };
  }
  if (
    config &&
    config.pending_restart_sections.some((sec) => sectionGroupId(sec) === groupId)
  ) {
    return { tone: 'warn', title: '存在待重启生效的变更' };
  }
  return null;
}

export interface ParsedDriveAuthError {
  message: string;
  driveAuth: DriveAuthStatus | null;
  unsupported: boolean;
}

export function parseDriveAuthApiError(err: unknown): ParsedDriveAuthError {
  if (!(err instanceof ApiError)) {
    return {
      message: err instanceof Error ? err.message : String(err),
      driveAuth: null,
      unsupported: false,
    };
  }

  let message = err.body || `HTTP ${err.status}`;
  let driveAuth: DriveAuthStatus | null = null;
  try {
    const parsed = JSON.parse(err.body) as {
      error?: unknown;
      drive_auth?: unknown;
    };
    driveAuth =
      parsed.drive_auth &&
      typeof parsed.drive_auth === 'object' &&
      'status' in parsed.drive_auth &&
      'credentials_configured' in parsed.drive_auth
        ? (parsed.drive_auth as DriveAuthStatus)
        : null;
    if (typeof parsed.error === 'string' && parsed.error.trim().length > 0) {
      message = parsed.error;
    }
  } catch {
    // plain text error body
  }

  // Interim ADR-0006 (#221/#222): backend returns 400 until pan115/quark DriveAuthSession implementations land.
  const unsupported =
    err.status === 400 && message.includes('does not support OAuth auth session');
  return { message, driveAuth, unsupported };
}

export function formatDriveTimestamp(iso: string | null): string {
  if (!iso) return '—';
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return date.toLocaleString('zh-CN', { hour12: false });
}

const INTEGRATION_TEST_TARGETS: ReadonlySet<ConfigSectionName> = new Set<ConfigSectionName>([
  'pan1',
  'tmdb',
  'openai',
  'emby',
  'telegram',
]);

export function isIntegrationTestableSection(
  section: ConfigSectionName,
): section is IntegrationTestTarget {
  return INTEGRATION_TEST_TARGETS.has(section);
}

export function integrationDisplayName(target: IntegrationTestTarget): string {
  switch (target) {
    case 'pan1':
      return '123 分享社区';
    case 'tmdb':
      return 'TMDB';
    case 'openai':
      return 'OpenAI';
    case 'emby':
      return 'Emby 通知';
    case 'telegram':
      return 'Telegram 机器人';
  }
}

export interface ParsedIntegrationCheckError {
  message: string;
  result: IntegrationCheckResult | null;
}

export function parseIntegrationCheckError(err: unknown): ParsedIntegrationCheckError {
  if (!(err instanceof ApiError)) {
    return {
      message: err instanceof Error ? err.message : String(err),
      result: null,
    };
  }

  try {
    const parsed = JSON.parse(err.body) as {
      target?: unknown;
      ok?: unknown;
      checked_at?: unknown;
      message?: unknown;
      details?: unknown;
      error?: unknown;
    };
    if (
      typeof parsed.target === 'string' &&
      typeof parsed.ok === 'boolean' &&
      typeof parsed.checked_at === 'string' &&
      typeof parsed.message === 'string'
    ) {
      const result: IntegrationCheckResult = {
        target: parsed.target as IntegrationTestTarget,
        ok: parsed.ok,
        checked_at: parsed.checked_at,
        message: parsed.message,
        details:
          parsed.details && typeof parsed.details === 'object'
            ? (parsed.details as IntegrationCheckResult['details'])
            : null,
        error: typeof parsed.error === 'string' ? parsed.error : null,
      };
      const message = result.error?.trim() ? result.error : result.message;
      return { message, result };
    }

    const message =
      typeof parsed.error === 'string' && parsed.error.trim().length > 0
        ? parsed.error
        : err.body || `HTTP ${err.status}`;
    return { message, result: null };
  } catch {
    return {
      message: err.body || `HTTP ${err.status}`,
      result: null,
    };
  }
}

export function formatIntegrationCheckDetails(
  details: IntegrationProbeDetails | null | undefined,
): string[] {
  if (!details) return [];
  switch (details.kind) {
    case 'pan1':
      return [`UID: ${details.uid}`];
    case 'openai': {
      const chips = [`模型: ${details.model}`];
      if (details.listed_models_count !== undefined) {
        chips.push(`可用列表: ${details.listed_models_count} 个`);
      }
      if (details.model_listed === true) {
        chips.push('模型在列');
      } else if (details.model_listed === false) {
        chips.push('模型未在列表出现');
      }
      return chips;
    }
    case 'emby': {
      const chips: string[] = [];
      if (details.server_name) chips.push(`服务: ${details.server_name}`);
      if (details.version) chips.push(`版本: ${details.version}`);
      if (details.server_id) chips.push(`ID: ${details.server_id}`);
      chips.push(details.notify_enabled ? '增量通知: 已启用' : '增量通知: 未启用');
      return chips;
    }
    case 'telegram': {
      const chips: string[] = [];
      if (details.username) chips.push(`@${details.username}`);
      if (details.first_name) chips.push(details.first_name);
      chips.push(`Bot ID: ${details.bot_id}`);
      return chips;
    }
  }
}
