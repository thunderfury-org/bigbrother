import {
  ApiError,
  type DriveAuthActionKind,
  type DriveAuthorizationState,
  type DriveAuthStatus,
  type DriveConfigView,
  type DrivePatch,
  type DriveProviderKind,
} from '../api';
import {
  UNCONFIGURED_SECRET,
  createSecretFieldState,
  isSecretFieldDirty,
  toSecretUpdate,
  type SecretFieldState,
} from './secrets';

export const DEFAULT_AUTH_SERVER_BASE_URL = 'https://api.oplist.org';
export const DEFAULT_QUARK_TV_AUTH_SERVER_BASE_URL = 'http://api.extscreen.com/quarkdrive';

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
    return '网盘 ID 须为 1 至 64 位字母、数字、下划线或连字符';
  }
  if (id === 'reorder') {
    return '网盘 ID 不能为保留字 reorder';
  }
  if (existingIds.includes(id)) {
    return `网盘 ID "${id}" 已存在`;
  }
  return null;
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
  device_id: string;
  tv_auth_server_base_url: string;
}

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
        device_id: '',
        tv_auth_server_base_url: '',
      };
    case 'pan115':
      return {
        ...base,
        username: '',
        password: createSecretFieldState(UNCONFIGURED_SECRET),
        auth_server_base_url: '',
        client_id: drive.client_id,
        refresh_token: createSecretFieldState(drive.refresh_token),
        cookie: createSecretFieldState(drive.cookie),
        device_id: '',
        tv_auth_server_base_url: '',
      };
    case 'quark':
      return {
        ...base,
        username: '',
        password: createSecretFieldState(UNCONFIGURED_SECRET),
        auth_server_base_url: '',
        client_id: '',
        refresh_token: createSecretFieldState(drive.refresh_token),
        cookie: createSecretFieldState(drive.cookie),
        device_id: drive.device_id,
        tv_auth_server_base_url: drive.tv_auth_server_base_url,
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
    auth_server_base_url: provider === 'pan123' ? DEFAULT_AUTH_SERVER_BASE_URL : '',
    client_id: '',
    refresh_token: createSecretFieldState(UNCONFIGURED_SECRET),
    cookie: createSecretFieldState(UNCONFIGURED_SECRET),
    device_id: '',
    tv_auth_server_base_url: provider === 'quark' ? DEFAULT_QUARK_TV_AUTH_SERVER_BASE_URL : '',
  };
}

export function isCreateDriveDraftDirty(draft: DriveDraft): boolean {
  return (
    draft.remote_path.trim().length > 0 ||
    draft.username.trim().length > 0 ||
    draft.client_id.trim().length > 0 ||
    draft.device_id.trim().length > 0 ||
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
        client_id: draft.client_id,
        refresh_token: toSecretUpdate(draft.refresh_token, true),
        cookie: toSecretUpdate(draft.cookie, true),
      };
    case 'quark':
      return {
        ...base,
        cookie: toSecretUpdate(draft.cookie, true),
        refresh_token: toSecretUpdate(draft.refresh_token, true),
        device_id: draft.device_id,
        tv_auth_server_base_url: draft.tv_auth_server_base_url,
      };
  }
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
        draft.client_id !== drive.client_id ||
        isSecretFieldDirty(draft.refresh_token, true) ||
        isSecretFieldDirty(draft.cookie, true)
      );
    case 'quark':
      return (
        draft.device_id !== drive.device_id ||
        draft.tv_auth_server_base_url !== drive.tv_auth_server_base_url ||
        isSecretFieldDirty(draft.refresh_token, true) ||
        isSecretFieldDirty(draft.cookie, true)
      );
  }
}

export function computeDirtyDrives(
  config: { sections: { drives: DriveConfigView[] } } | null,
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
      return drive.refresh_token.configured || drive.cookie.configured;
    case 'quark':
      return drive.cookie.configured || drive.refresh_token.configured;
  }
}

export interface DriveAuthBannerInfo {
  tone: 'warn' | 'danger';
  title: string;
  detail: string;
  targetDriveId: string | null;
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
      detail: '请前往对应网盘点击「测试连接」尝试自动续期，或点击「重新授权」刷新令牌。',
      targetDriveId: expired.length === 1 ? expired[0].id : null,
    };
  }
  const unauthorized = enabled.filter((d) => authMap[d.id]?.status?.status === 'unauthorized');
  if (unauthorized.length > 0) {
    const names = unauthorized.map((d) => d.name || d.id).join('、');
    return {
      tone: 'warn',
      title: `${unauthorized.length} 个网盘尚未完成授权：${names}`,
      detail: '凭据已保存，但当前未持有有效访问令牌。请前往对应网盘完成连接测试或授权。',
      targetDriveId: unauthorized.length === 1 ? unauthorized[0].id : null,
    };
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

  // Backend returns 400 when a drive provider (such as quark) does not support OAuth/token auth session.
  const unsupported =
    err.status === 400 && message.includes('does not support OAuth auth session');
  return { message, driveAuth, unsupported };
}
