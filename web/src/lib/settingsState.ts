import {
  ApiError,
  type DriveAuthActionKind,
  type DriveAuthorizationState,
  type EditableConfigSection,
  type IntegrationCheckResult,
  type IntegrationProbeDetails,
  type IntegrationTestTarget,
  type Pan123AuthStatus,
  type SecretStatus,
  type SecretUpdate,
} from './api';

export type SecretKind = 'password' | 'secret';
export type SettingsTabId = 'drives' | 'media' | 'metadata' | 'services';
export type ConfigSectionName = EditableConfigSection | 'console';
export type SectionReloadKind = 'live' | 'restart' | 'readonly';

export interface SectionReloadBadge {
  kind: SectionReloadKind;
  label: string;
}

const HOT_RELOAD_SECTIONS: ReadonlySet<ConfigSectionName> = new Set<ConfigSectionName>([
  'pan123',
  'pan115',
  'pan1',
  'tmdb',
  'openai',
  'telegram',
  'emby',
  'library',
]);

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
    return '保存后将清空当前配置值';
  }
  if (state.status.configured) {
    return kind === 'password' ? '已配置密码，留空保持不变' : '已配置，留空保持不变';
  }
  return '未配置，输入新值（留空保持不变）';
}

export function secretStatusSummary(state: SecretFieldState, kind: SecretKind = 'secret'): string {
  if (state.pendingClear) {
    return '待清除（保存后生效）';
  }
  if (state.input.length > 0) {
    return '待更新（保存后生效）';
  }
  if (state.status.configured) {
    if (kind === 'password') {
      return '已配置（密码不回显）';
    }
    return state.status.preview ? `已配置 (${state.status.preview})` : '已配置';
  }
  return '未配置';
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
      return 'Media Server (本地 STRM 服务)';
    case 'emby_proxy':
      return 'Emby Proxy';
    case 'console':
      return 'Web 控制台';
    default:
      return section;
  }
}

export function sectionTabId(section: string): SettingsTabId | null {
  switch (section) {
    case 'pan123':
    case 'pan1':
    case 'pan115':
      return 'drives';
    case 'library':
    case 'media_server':
      return 'media';
    case 'tmdb':
    case 'openai':
    case 'telegram':
    case 'emby':
      return 'metadata';
    case 'emby_proxy':
    case 'console':
      return 'services';
    default:
      return null;
  }
}

export function isHotReloadSection(section: ConfigSectionName): boolean {
  return HOT_RELOAD_SECTIONS.has(section);
}

export function sectionReloadBadge(
  section: ConfigSectionName,
  pendingRestartSections: readonly string[],
): SectionReloadBadge {
  if (section === 'console') {
    return { kind: 'readonly', label: '只读 · 需重启生效' };
  }
  if (isHotReloadSection(section)) {
    return { kind: 'live', label: '保存后立即生效' };
  }
  return {
    kind: 'restart',
    label: pendingRestartSections.includes(section) ? '需重启生效（已变更）' : '需重启生效',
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
        title: '123 云盘（Library Drive）尚未完成授权',
        detail: '当前未持有有效访问令牌，请前往「网盘与社区认证」执行「测试连接」或「重新授权」。',
      };
    case 'expired':
      return {
        tone: 'danger',
        title: '123 云盘（Library Drive）访问令牌已过期',
        detail: '可点击「测试连接」尝试自动续期，或点击「重新授权」重新签发令牌。',
      };
  }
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
