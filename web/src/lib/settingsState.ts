import {
  ApiError,
  type ConfigResponse,
  type DriveAuthActionKind,
  type DriveAuthorizationState,
  type DriveConfigView,
  type EditableConfigSection,
  type IntegrationCheckResult,
  type IntegrationProbeDetails,
  type IntegrationTestTarget,
  type Pan123AuthStatus,
  type Pan123DriveConfigView,
  type SecretStatus,
  type SecretUpdate,
} from './api';

export type SecretKind = 'password' | 'secret';
export type SettingsGroupId = 'drives' | 'library' | 'messaging' | 'playback';
export type SettingsTabId = SettingsGroupId;
export type ConfigSectionName = EditableConfigSection | 'console';
export type SectionReloadKind = 'live' | 'restart' | 'readonly';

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
    sublabel: '123 云盘、分享社区、115',
    description: '管理媒体库主网盘、分享社区与公开链接解析',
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

export function selectPrimaryPan123Drive(
  drives: readonly DriveConfigView[],
): Pan123DriveConfigView | null {
  const indexed = drives
    .map((drive, index) => ({ drive, index }))
    .filter((entry): entry is { drive: Pan123DriveConfigView; index: number } => {
      return entry.drive.provider === 'pan123';
    });
  if (indexed.length === 0) {
    return null;
  }
  const pool = indexed.some((entry) => entry.drive.enabled)
    ? indexed.filter((entry) => entry.drive.enabled)
    : indexed;
  pool.sort((a, b) => b.drive.priority - a.drive.priority || a.index - b.index);
  return pool[0].drive;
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
  name: string;
  enabled: boolean;
  priority: number;
  remote_path: string;
  username: string;
  password: SecretFieldState;
  auth_server_base_url: string;
}

export interface SettingsDrafts {
  drives: DriveDraft;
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

const UNCONFIGURED_SECRET: SecretStatus = { configured: false, preview: null };

export function createInitialDrafts(): SettingsDrafts {
  return {
    drives: {
      drive_id: 'pan123-main',
      exists: false,
      name: '123 云盘',
      enabled: false,
      priority: 100,
      remote_path: '',
      username: '',
      password: createSecretFieldState(UNCONFIGURED_SECRET),
      auth_server_base_url: 'https://api.oplist.org',
    },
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
    case 'drives': {
      const primary = selectPrimaryPan123Drive(s.drives);
      if (primary) {
        return {
          drive_id: primary.id,
          exists: true,
          name: primary.name,
          enabled: primary.enabled,
          priority: primary.priority,
          remote_path: primary.remote_path,
          username: primary.username,
          password: createSecretFieldState(primary.password),
          auth_server_base_url: primary.auth_server_base_url,
        } as SettingsDrafts[K];
      }
      return {
        drive_id: 'pan123-main',
        exists: false,
        name: '123 云盘',
        enabled: true,
        priority: 100,
        remote_path: '',
        username: '',
        password: createSecretFieldState(UNCONFIGURED_SECRET),
        auth_server_base_url: 'https://api.oplist.org',
      } as SettingsDrafts[K];
    }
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
): DirtySectionsMap {
  if (!config) {
    return { ...CLEAN_DIRTY_SECTIONS };
  }
  const s = config.sections;
  const trimStr = (val: string | number | null | undefined) => String(val ?? '').trim();
  const primaryPan123 = selectPrimaryPan123Drive(s.drives);
  const drivesDirty = primaryPan123
    ? drafts.drives.name !== primaryPan123.name ||
      drafts.drives.enabled !== primaryPan123.enabled ||
      drafts.drives.remote_path !== primaryPan123.remote_path ||
      drafts.drives.username !== primaryPan123.username ||
      drafts.drives.auth_server_base_url !== primaryPan123.auth_server_base_url ||
      isSecretFieldDirty(drafts.drives.password, false)
    : drafts.drives.remote_path.trim().length > 0 ||
      drafts.drives.username.trim().length > 0 ||
      isSecretFieldDirty(drafts.drives.password, false);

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

export function driveAuthNeedsAttention(auth: Pan123AuthStatus | null): boolean {
  return auth !== null && (auth.status === 'unauthorized' || auth.status === 'expired');
}

export interface DriveAuthBannerInfo {
  tone: 'warn' | 'danger';
  title: string;
  detail: string;
}

export function driveAuthBanner(auth: Pan123AuthStatus | null): DriveAuthBannerInfo | null {
  if (!auth) {
    return null;
  }
  switch (auth.status) {
    case 'unconfigured':
    case 'authorized':
      return null;
    case 'unauthorized':
      return {
        tone: 'warn',
        title: '123 云盘尚未完成授权',
        detail: '账号凭据已保存，但当前未持有有效访问令牌。请执行测试连接或重新授权。',
      };
    case 'expired':
      return {
        tone: 'danger',
        title: '123 云盘访问令牌已过期',
        detail: '可点击测试连接尝试自动续期，或点击重新授权重新获取令牌。',
      };
  }
}

export type ReadinessTone = 'ok' | 'warn' | 'danger' | 'muted' | 'optional';

export interface ReadinessItem {
  id: 'pan123' | 'library' | 'tmdb' | 'telegram';
  label: string;
  statusLabel: string;
  tone: ReadinessTone;
  required: boolean;
  group: SettingsGroupId;
  anchorId: string;
}

export function computeReadinessItems(
  config: ConfigResponse,
  driveAuth: Pan123AuthStatus | null,
): ReadinessItem[] {
  let pan123Tone: ReadinessTone = 'muted';
  let pan123Status = '待配置';

  if (driveAuth) {
    switch (driveAuth.status) {
      case 'authorized':
        pan123Tone = 'ok';
        pan123Status = '已授权';
        break;
      case 'expired':
        pan123Tone = 'danger';
        pan123Status = '已过期';
        break;
      case 'unauthorized':
        pan123Tone = 'warn';
        pan123Status = '待授权';
        break;
      case 'unconfigured':
        pan123Tone = 'muted';
        pan123Status = '待配置';
        break;
    }
  }

  const libraryReady = config.sections.library.local_path.trim().length > 0;
  const tmdbReady = config.sections.tmdb.api_key.configured;
  const telegramReady = config.sections.telegram.bot_token.configured;

  return [
    {
      id: 'pan123',
      label: '123 云盘',
      statusLabel: pan123Status,
      tone: pan123Tone,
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
  driveAuth: Pan123AuthStatus | null,
  dirtyMap: Partial<Record<EditableConfigSection, boolean>>,
): GroupIndicator | null {
  if (groupId === 'drives' && driveAuth?.status === 'expired') {
    return { tone: 'danger', title: '123 云盘令牌已过期' };
  }
  if (dirtySectionsInGroup(groupId, dirtyMap).length > 0) {
    return { tone: 'dirty', title: '存在未保存更改' };
  }
  if (groupId === 'drives' && driveAuth?.status === 'unauthorized') {
    return { tone: 'warn', title: '123 云盘尚未授权' };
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
  driveAuth: Pan123AuthStatus | null;
}

export function parseDriveAuthApiError(err: unknown): ParsedDriveAuthError {
  if (!(err instanceof ApiError)) {
    return {
      message: err instanceof Error ? err.message : String(err),
      driveAuth: null,
    };
  }

  try {
    const parsed = JSON.parse(err.body) as {
      error?: unknown;
      drive_auth?: unknown;
    };
    const driveAuth =
      parsed.drive_auth &&
      typeof parsed.drive_auth === 'object' &&
      'status' in parsed.drive_auth &&
      'credentials_configured' in parsed.drive_auth
        ? (parsed.drive_auth as Pan123AuthStatus)
        : null;
    const message =
      typeof parsed.error === 'string' && parsed.error.trim().length > 0
        ? parsed.error
        : err.body || `HTTP ${err.status}`;
    return { message, driveAuth };
  } catch {
    return {
      message: err.body || `HTTP ${err.status}`,
      driveAuth: null,
    };
  }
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
